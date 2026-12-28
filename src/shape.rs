//! Checks a model before it is sliced. The model is cut into layers of solid plastic, which go through the same
//! check as a sliced file; what only the model can tell (thin walls, narrow gaps, holes, the best way up) is added.

use crate::check::{Finding, Level, Limits, Report, check as check_print};
use crate::gcode::{Layer, Line, Print};
use crate::model::{Tri, V, bounds, cross, dot, sub};

/// Layers as most people print them.
const LAYER: f32 = 0.2;
/// Rows of plastic lie this close, as wide as a cell of the check.
const ROW: f32 = 0.25;
/// Faces that lean out further than this from upright need support (the cosine of 45 degrees).
const STEEP: f32 = 0.7072;
/// Larger models than this do not fit most printers, and turning them takes long.
const LARGE: f32 = 400.0;

/// What a model has on top of the report.
#[derive(Clone, Debug)]
pub struct Advice {
    /// Support it needs the way it lies now, in mm3 of space to fill.
    pub support: f32,
    /// A better way up, if there is one.
    pub best: Option<Turn>,
}

/// A way to turn the model: around X, then around Y, in degrees, as slicers have it.
#[derive(Clone, Debug)]
pub struct Turn {
    pub x: f32,
    pub y: f32,
    pub support: f32,
    pub verdict: &'static str,
}

/// Turns the model and puts it back on the plate.
pub fn turned(tris: &[Tri], x: f32, y: f32) -> Vec<Tri> {
    // Quarter turns must not leave faces a hair off level.
    let of = |d: f32| {
        let (s, c) = (d as f64).to_radians().sin_cos();
        let near = |v: f64| if v.abs() < 1e-7 { 0.0 } else { v };
        (near(s), near(c))
    };
    let ((sx, cx), (sy, cy)) = (of(x), of(y));
    let mut o: Vec<Tri> = tris
        .iter()
        .map(|t| {
            t.map(|v| {
                let v = v.map(|c| c as f64);
                let (b, c) = (v[1] * cx - v[2] * sx, v[1] * sx + v[2] * cx);
                [(v[0] * cy + c * sy) as f32, b as f32, (-v[0] * sy + c * cy) as f32]
            })
        })
        .collect();
    let low = bounds(&o)[0][2];
    o.iter_mut().flatten().for_each(|v| v[2] -= low);
    o
}

/// The model as layers of solid plastic, without any support.
pub fn slice(tris: &[Tri]) -> Print {
    let [low, high] = bounds(tris);
    let count = ((high[2] / LAYER).round() as usize).max(1);
    let rows = ((high[1] - low[1]) / ROW).ceil() as usize + 1;
    let mut p = Print::default();
    // The cut lies a hair off the middle of the layer, and rows off round numbers, where corners rarely are.
    let cut = |i: usize| (i as f64 + 0.5137) * LAYER as f64;
    let row = |j: f64| low[1] as f64 + (j + 0.5071) * ROW as f64;
    let mut start = vec![vec![]; count];
    for (i, t) in tris.iter().enumerate() {
        let (a, b) = t.iter().fold((f32::MAX, f32::MIN), |r, v| (r.0.min(v[2]), r.1.max(v[2])));
        let n = (((a / LAYER) as f64 - 0.5137).ceil().max(0.0)) as usize;
        if n < count && cut(n) <= b as f64 {
            start[n].push(i as u32);
        }
    }
    let (mut open, mut cross): (Vec<u32>, Vec<Vec<(f32, i8)>>) = (vec![], vec![vec![]; rows]);
    for (n, fresh) in start.iter().enumerate() {
        let z = cut(n);
        open.extend(fresh);
        open.retain(|&i| {
            let t = &tris[i as usize];
            let up = t.map(|v| v[2] as f64 > z);
            if up[0] == up[1] && up[1] == up[2] {
                return t.iter().any(|v| v[2] as f64 > z);
            }
            // The edge from below to above, and the one back. Neighbours cut the edge they share alike.
            let edge = |k: usize| {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                let (a, b) = if a[2] < b[2] { (a, b) } else { (b, a) };
                let f = (z - a[2] as f64) / (b[2] as f64 - a[2] as f64);
                [a[0] as f64 + (b[0] as f64 - a[0] as f64) * f, a[1] as f64 + (b[1] as f64 - a[1] as f64) * f]
            };
            let rise = (0..3).find(|&k| !up[k] && up[(k + 1) % 3]).unwrap();
            let fall = (0..3).find(|&k| up[k] && !up[(k + 1) % 3]).unwrap();
            let (a, b) = (edge(rise), edge(fall));
            // Seen from above, plastic lies to one side of the way from `a` to `b`.
            let (s, a, b) = if a[1] < b[1] { (1i8, a, b) } else { (-1, b, a) };
            let first = ((a[1] - row(0.0)) / ROW as f64).ceil().max(0.0) as usize;
            for (j, list) in cross.iter_mut().enumerate().skip(first) {
                let y = row(j as f64);
                if y >= b[1] {
                    break;
                }
                if y >= a[1] {
                    list.push(((a[0] + (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1])) as f32, s));
                }
            }
            true
        });
        let from = p.lines.len();
        let mut area = 0.0;
        for (j, list) in cross.iter_mut().enumerate() {
            list.sort_by(|a, b| a.0.total_cmp(&b.0));
            // Inside is where more faces have been entered than left. A hole in the mesh leaves the last one open.
            let (mut deep, mut enter) = (0i32, 0.0);
            for &(x, s) in list.iter() {
                let was = deep;
                deep += s as i32;
                if was == 0 {
                    enter = x;
                } else if deep == 0 && x > enter {
                    let (y, half) = (row(j as f64) as f32, (ROW / 2.0).min((x - enter) / 2.0));
                    area += (x - enter) * ROW;
                    p.lines.push(Line { a: [enter + half, y], b: [x - half, y], width: ROW, support: false });
                }
            }
            list.clear();
        }
        let z = (n + 1) as f32 * LAYER;
        // Nothing is known of the speed, so nothing is said about cooling.
        p.layers.push(Layer { z, height: LAYER, bottom: n as f32 * LAYER, from, to: p.lines.len(), seconds: f32::INFINITY, volume: area * LAYER });
    }
    // Something thinner than the rows may leave the first layers empty.
    while p.layers.first().is_some_and(|l| l.from == l.to) {
        p.layers.remove(0);
    }
    p
}

/// Checks a model as it lies, and looks for a better way up.
pub fn check(tris: &[Tri], lim: &Limits) -> Result<(Print, Report, Advice), String> {
    let (p, mut r) = as_it_lies(tris, lim)?;
    let mesh = Mesh::new(tris);
    mesh.faults(&mut r.findings);
    mesh.thin(lim, &mut r.findings);
    let support = needed(&r, support(tris).0);
    let best = best_way(tris, lim, support, &r, p.lines.len());
    r.findings.sort_by(|a, b| b.level.cmp(&a.level).then(a.z.total_cmp(&b.z)));
    let [a, b] = bounds(tris);
    r.size = [a[0], a[1], 0.0, b[0], b[1], b[2]];
    Ok((p, r, Advice { support, best }))
}

fn as_it_lies(tris: &[Tri], lim: &Limits) -> Result<(Print, Report), String> {
    let p = slice(tris);
    if p.lines.is_empty() {
        return Err("the model encloses nothing: its surfaces do not close, or it is thinner than plastic can be laid".into());
    }
    let r = check_print(&p, lim);
    Ok((p, r))
}

/// Support counts only where something fails without it: short ledges and bridges print well.
fn needed(r: &Report, support: f32) -> f32 {
    if r.findings.iter().any(|f| matches!(f.code, "floating" | "overhang" | "long-bridge")) { support } else { 0.0 }
}

fn rank(verdict: &str) -> u8 {
    match verdict {
        "ok" => 0,
        "risky" => 1,
        _ => 2,
    }
}

/// The ways up worth trying: onto its largest faces, and every 45 degrees.
fn ways(tris: &[Tri]) -> Vec<V> {
    let mut faces: Vec<(V, f32)> = vec![];
    for t in tris {
        let c = cross(sub(t[1], t[0]), sub(t[2], t[0]));
        let a = dot(c, c).sqrt();
        if a > 0.0 {
            let n = c.map(|v| v / a);
            match faces.iter().position(|f| dot(f.0, n) > 0.9998) {
                Some(i) => faces[i].1 += a,
                None if faces.len() < 128 => faces.push((n, a)),
                None => {}
            }
        }
    }
    faces.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut o: Vec<V> = vec![];
    let grid = (0..27).filter(|&i| i != 13).map(|i| [(i % 3 - 1) as f32, (i / 3 % 3 - 1) as f32, (i / 9 - 1) as f32]).map(|v| v.map(|c| c / dot(v, v).sqrt()));
    for d in faces.iter().take(16).map(|f| f.0).chain(grid) {
        if d[2] > -0.9998 && o.iter().all(|k| dot(*k, d) < 0.9998) {
            o.push(d);
        }
    }
    o
}

/// Turns that bring the side facing `d` onto the plate.
fn turn_to(d: V) -> [f32; 2] {
    let r = d[1].hypot(d[2]);
    let x = if r < 1e-4 { 0.0 } else { (-90.0 - d[2].atan2(d[1]).to_degrees() + 540.0) % 360.0 - 180.0 };
    let y = d[0].atan2(r).to_degrees();
    // Whole degrees where that is what was meant.
    [x, y].map(|v| if (v - v.round()).abs() < 0.02 { v.round() } else { (v * 100.0).round() / 100.0 }).map(|v| if v == -180.0 { 180.0 } else { v })
}

fn best_way(tris: &[Tri], lim: &Limits, now: f32, r: &Report, lines: usize) -> Option<Turn> {
    let rank_now = rank(as_verdict(r));
    let [low, high] = bounds(tris);
    if rank_now == 0 || (0..3).any(|k| high[k] - low[k] > LARGE) {
        return None;
    }
    // Support costs plastic and time, and so does height. Of ways as good, a quarter turn is the easiest.
    let look = |d: &V| {
        let [x, y] = turn_to(*d);
        let (support, tall) = support(&turned(tris, x, y));
        let square = x % 90.0 == 0.0 && y % 90.0 == 0.0;
        (support + tall * 5.0 + if square { 0.0 } else { 80.0 }, x, y, support, square)
    };
    let mut list = each(&ways(tris), look);
    list.sort_by(|a, b| a.0.total_cmp(&b.0));
    // The quarter turns are always measured, and the most promising of the others.
    let mut others = 0;
    list.retain(|w| w.4 || { others += 1; others <= 5 });
    let try_it = |&(cost, x, y, support, _): &(f32, f32, f32, f32, bool)| {
        let (_, r) = as_it_lies(&turned(tris, x, y), lim).ok()?;
        // Supports help against everything but this.
        let falls = r.findings.iter().any(|f| f.code == "tips-over");
        (!falls).then(|| (rank(r.verdict()), cost, Turn { x, y, support: needed(&r, support), verdict: r.verdict() }))
    };
    // Cheapest first, so the first with nothing wrong is the best. A model as large as a printer gets fewer tries.
    list.truncate((3_000_000 / lines.max(1)).clamp(1, 16));
    let mut tried = vec![];
    for some in list.chunks(4) {
        tried.extend(each(some, try_it).into_iter().flatten());
        if tried.iter().any(|t| t.0 == 0) {
            break;
        }
    }
    let (k, _, t) = tried.into_iter().min_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)))?;
    // Worth turning for a better verdict, or for a good deal less support.
    (k < rank_now || t.support < now * 0.7 && now - t.support > 200.0).then_some(t)
}

/// The verdict on how it lies: thin walls and holes stay whichever way it is turned.
fn as_verdict(r: &Report) -> &'static str {
    let own = |f: &&Finding| !matches!(f.code, "thin-wall" | "narrow-gap" | "open-mesh");
    match r.findings.iter().filter(own).map(|f| f.level).max() {
        None => "ok",
        Some(Level::Warning) => "risky",
        Some(Level::Failure) => "fail",
    }
}

/// Runs `f` on everything, on all processors where there are any.
fn each<T: Sync, R: Send>(list: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    if cfg!(target_arch = "wasm32") {
        return list.iter().map(f).collect();
    }
    let n = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut o: Vec<(usize, R)> = std::thread::scope(|s| {
        let work = || {
            let mut mine = vec![];
            while let Some((i, t)) = Some(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)).and_then(|i| list.get(i).map(|t| (i, t))) {
                mine.push((i, f(t)));
            }
            mine
        };
        let all: Vec<_> = (0..n).map(|_| s.spawn(work)).collect();
        all.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    o.sort_by_key(|x| x.0);
    o.into_iter().map(|x| x.1).collect()
}

/// The space under steep faces that support would fill, in mm3, and the height of the model.
/// Looks straight down through the model at evenly spaced places.
fn support(tris: &[Tri]) -> (f32, f32) {
    let [low, high] = bounds(tris);
    let step = (((high[0] - low[0]) * (high[1] - low[1])).sqrt() / 160.0).clamp(0.2, 4.0) as f64;
    let wide = ((high[0] - low[0]) as f64 / step) as usize + 2;
    let mut hits: Vec<(u32, f32, i8, bool)> = vec![];
    for t in tris {
        // Places to look are off round numbers, so that they rarely meet an edge.
        let p = t.map(|v| [(v[0] - low[0]) as f64 / step - 0.4931, (v[1] - low[1]) as f64 / step - 0.5077]);
        let turn = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[1][1] - p[0][1]) * (p[2][0] - p[0][0]);
        if turn == 0.0 {
            continue;
        }
        let c = cross(sub(t[1], t[0]), sub(t[2], t[0]));
        let steep = c[2] < -STEEP * dot(c, c).sqrt();
        let span = |k: usize| (p.iter().fold(f64::MAX, |a, v| a.min(v[k])).ceil().max(0.0) as usize, p.iter().fold(f64::MIN, |a, v| a.max(v[k])));
        let ((x0, x1), (y0, y1)) = (span(0), span(1));
        for y in (y0..).take_while(|&y| y as f64 <= y1) {
            for x in (x0..).take_while(|&x| x as f64 <= x1) {
                let q = [x as f64, y as f64];
                let side = |a: [f64; 2], b: [f64; 2]| {
                    // Both faces at an edge must agree on which side of it a place is.
                    let (a, b, s) = if a < b { (a, b, 1.0) } else { (b, a, -1.0) };
                    s * ((b[0] - a[0]) * (q[1] - a[1]) - (b[1] - a[1]) * (q[0] - a[0]))
                };
                let (a, b, c) = (side(p[1], p[2]), side(p[2], p[0]), side(p[0], p[1]));
                if (a > 0.0) == (turn > 0.0) && (b > 0.0) == (turn > 0.0) && (c > 0.0) == (turn > 0.0) {
                    let z = (a * t[0][2] as f64 + b * t[1][2] as f64 + c * t[2][2] as f64) / (a + b + c);
                    hits.push(((y * wide + x) as u32, z as f32, if turn > 0.0 { -1 } else { 1 }, steep));
                }
            }
        }
    }
    hits.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut sum = 0.0f64;
    for place in hits.chunk_by(|a, b| a.0 == b.0) {
        let (mut deep, mut top) = (0i32, 0f32);
        for &(_, z, s, steep) in place {
            if deep == 0 && s > 0 && steep && z - top > 0.3 {
                sum += (z - top) as f64;
            }
            deep += s as i32;
            if deep == 0 {
                top = z;
            }
        }
    }
    ((sum * step * step) as f32, high[2])
}

/// The triangles sorted into boxes, to ask what a short ray meets.
struct Mesh<'a> {
    tris: &'a [Tri],
    low: V,
    size: f32,
    n: [usize; 3],
    /// The triangles of box `i` are `list[from[i]..from[i + 1]]`.
    from: Vec<u32>,
    list: Vec<u32>,
}

impl<'a> Mesh<'a> {
    fn new(tris: &'a [Tri]) -> Self {
        let [low, high] = bounds(tris);
        let d = sub(high, low);
        let size = (d[0].max(d[1]).max(d[2]) / 96.0).max(0.8);
        let n = d.map(|v| (v / size) as usize + 1);
        let mut m = Mesh { tris, low, size, n, from: vec![0; n[0] * n[1] * n[2] + 1], list: vec![] };
        let mut at = vec![];
        for (i, t) in tris.iter().enumerate() {
            m.boxes(t, |b| at.push((b as u32, i as u32)));
        }
        at.iter().for_each(|b| m.from[b.0 as usize + 1] += 1);
        for i in 1..m.from.len() {
            m.from[i] += m.from[i - 1];
        }
        let mut next = m.from.clone();
        m.list = vec![0; at.len()];
        for (b, i) in at {
            m.list[next[b as usize] as usize] = i;
            next[b as usize] += 1;
        }
        m
    }

    fn cell(&self, v: V) -> [usize; 3] {
        std::array::from_fn(|k| (((v[k] - self.low[k]) / self.size).max(0.0) as usize).min(self.n[k] - 1))
    }

    fn at(&self, c: [usize; 3]) -> usize {
        (c[2] * self.n[1] + c[1]) * self.n[0] + c[0]
    }

    /// The boxes a triangle passes through.
    fn boxes(&self, t: &Tri, mut f: impl FnMut(usize)) {
        let [a, b] = bounds(std::slice::from_ref(t));
        let hair = 1e-3 * self.size;
        let (a, b) = (self.cell(a.map(|v| v - hair)), self.cell(b.map(|v| v + hair)));
        let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
        let far = (n[0].abs() + n[1].abs() + n[2].abs()) * self.size * 0.51;
        for z in a[2]..=b[2] {
            for y in a[1]..=b[1] {
                for x in a[0]..=b[0] {
                    let c = [x, y, z];
                    let mid: V = std::array::from_fn(|k| self.low[k] + (c[k] as f32 + 0.5) * self.size);
                    if dot(n, sub(mid, t[0])).abs() <= far {
                        f(self.at(c));
                    }
                }
            }
        }
    }

    fn inside(&self, c: usize) -> &[u32] {
        &self.list[self.from[c] as usize..self.from[c + 1] as usize]
    }

    /// The first face that a short ray from `p` meets which looks back at it: how far, or nothing.
    fn facing(&self, p: V, dir: V, normal: V, from: f32, to: f32) -> Option<f32> {
        let end: V = std::array::from_fn(|k| p[k] + dir[k] * to);
        let (a, b) = (self.cell(std::array::from_fn(|k| p[k].min(end[k]))), self.cell(std::array::from_fn(|k| p[k].max(end[k]))));
        let mut best = to;
        for z in a[2]..=b[2] {
            for y in a[1]..=b[1] {
                for x in a[0]..=b[0] {
                    for &i in self.inside(self.at([x, y, z])) {
                        let t = &self.tris[i as usize];
                        let c = cross(sub(t[1], t[0]), sub(t[2], t[0]));
                        // Two sides of a wall or a gap look in opposite ways; those of an edge do not.
                        if dot(c, normal) < -0.9 * dot(c, c).sqrt()
                            && let Some(d) = hit(p, dir, t)
                            && d > from
                            && d < best
                        {
                            best = d;
                        }
                    }
                }
            }
        }
        (best < to).then_some(best)
    }

    /// Is there plastic at `p`? Counts the faces straight above.
    fn solid(&self, p: V) -> bool {
        if (0..3).any(|k| p[k] < self.low[k]) {
            return false;
        }
        let c = self.cell(p);
        let mut deep = 0;
        for z in c[2]..self.n[2] {
            let edge = |z: usize| self.low[2] + z as f32 * self.size;
            for &i in self.inside(self.at([c[0], c[1], z])) {
                let t = &self.tris[i as usize];
                if let Some(d) = hit(p, [0.0, 0.0, 1.0], t).filter(|&d| d > 0.0) {
                    // A face in many boxes counts in the one where it is met.
                    let h = p[2] + d;
                    if (h >= edge(z) || z == c[2]) && (h < edge(z + 1) || z + 1 == self.n[2]) {
                        let c = cross(sub(t[1], t[0]), sub(t[2], t[0]));
                        deep += if c[2] > 0.0 { 1 } else { -1 };
                    }
                }
            }
        }
        deep > 0
    }

    /// Notes walls too thin and gaps too narrow to print.
    fn thin(&self, lim: &Limits, found: &mut Vec<Finding>) {
        let area = |t: &Tri| {
            let c = cross(sub(t[1], t[0]), sub(t[2], t[0]));
            (c, dot(c, c).sqrt())
        };
        let total: f64 = self.tris.iter().map(|t| area(t).1 as f64 / 2.0).sum();
        // Each place looked at stands for this much of the surface.
        let share = (total / 80_000.0).max(0.05);
        let (mut carry, mut k) = (0.5, 0u32);
        let (mut walls, mut gaps): (Vec<Spot>, Vec<Spot>) = (vec![], vec![]);
        for t in self.tris {
            let (c, twice) = area(t);
            if twice <= 0.0 {
                continue;
            }
            let n = c.map(|v| v / twice);
            carry += twice as f64 / 2.0 / share;
            while carry >= 1.0 {
                carry -= 1.0;
                k += 1;
                // Evenly spread places on the triangle.
                let (mut u, mut v) = ((k as f64 * 0.754_877_666_246_69).fract() as f32, (k as f64 * 0.569_840_290_998_05).fract() as f32);
                if u + v > 1.0 {
                    (u, v) = (1.0 - u, 1.0 - v);
                }
                let p: V = std::array::from_fn(|i| t[0][i] + (t[1][i] - t[0][i]) * u + (t[2][i] - t[0][i]) * v);
                let along = |d: f32| -> V { std::array::from_fn(|i| p[i] + n[i] * d) };
                // How thin it is up and down is a matter of layers, not of lines.
                if n[2].abs() < 0.7
                    && let Some(d) = self.facing(p, n.map(|v| -v), n, 1e-3, lim.wall[0] - 0.004)
                    && self.solid(along(-d / 2.0))
                    && !self.solid(along(0.01))
                    && !self.solid(along(-d - 0.01))
                {
                    walls.push((p, d));
                }
                let near = if n[2].abs() < 0.7 { lim.gap } else { lim.gap.min(LAYER) };
                if let Some(d) = self.facing(p, n, n, 0.02, near - 0.004)
                    && !self.solid(along(d / 2.0))
                    && self.solid(along(-0.01))
                    && self.solid(along(d + 0.01))
                {
                    gaps.push((p, d));
                }
            }
        }
        // A sharp edge is thin too, but only over a sliver.
        let least = (2.0f64.max(share * 2.0) / share).ceil() as usize;
        let mut note = |code, spots: Vec<Spot>, fail: f32, say: &dyn Fn(f32) -> String, fix| {
            let places = gather(spots, least);
            let Some(&(p, d)) = places.iter().min_by(|a, b| a.1.total_cmp(&b.1)) else { return };
            let level = if d < fail { Level::Failure } else { Level::Warning };
            found.push(Finding { code, level, layer: (p[2] / LAYER) as usize + 1, z: p[2], at: [p[0], p[1]], value: d, unit: "mm", text: say(d), fix, count: places.len() });
        };
        note("thin-wall", walls, lim.wall[1], &|d| format!("a wall is only {d:.2} mm thick, less than one line of plastic: slicers widen it or leave it out"), "make the wall at least as thick as the nozzle is wide, better twice that");
        note("narrow-gap", gaps, 0.0, &|d| format!("a gap of only {d:.2} mm may close up: both sides stick together"), "widen the gap to 0.3 mm or more where parts must move");
    }

    /// Notes edges where the surface does not close.
    fn faults(&self, found: &mut Vec<Finding>) {
        let name = |v: V| v.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, c| {
            let h = (h ^ (c + 0.0).to_bits() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            h ^ h >> 29
        });
        let mut edges: Vec<(u64, u64, i8, u32)> = vec![];
        for (i, t) in self.tris.iter().enumerate() {
            let n = t.map(name);
            for k in 0..3 {
                let (a, b) = (n[k], n[(k + 1) % 3]);
                if a != b {
                    edges.push((a.min(b), a.max(b), if a < b { 1 } else { -1 }, i as u32 * 3 + k as u32));
                }
            }
        }
        edges.sort_unstable();
        let open: Vec<u32> = edges.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)).filter(|g| g.iter().map(|e| e.2 as i32).sum::<i32>() != 0).map(|g| g[0].3).collect();
        if let Some(&e) = open.first() {
            let p = self.tris[e as usize / 3][e as usize % 3];
            let count = open.len();
            found.push(Finding {
                code: "open-mesh",
                level: Level::Warning,
                layer: (p[2] / LAYER) as usize + 1,
                z: p[2],
                at: [p[0], p[1]],
                value: count as f32,
                unit: "edges",
                text: format!("the surface does not close at {count} edges: the slicer may fill or leave out parts"),
                fix: "repair the model in your slicer or CAD program, then check again",
                count: 1,
            });
        }
    }
}

/// A place on the surface, and how thin it is there.
type Spot = (V, f32);

/// Puts places close together into one, and drops those with too few.
fn gather(spots: Vec<Spot>, least: usize) -> Vec<Spot> {
    let mut o: Vec<(V, Spot, usize)> = vec![];
    for s in spots {
        if let Some(g) = o.iter_mut().find(|g| dot(sub(g.0, s.0), sub(g.0, s.0)) < 25.0) {
            g.2 += 1;
            if s.1 < g.1.1 {
                g.1 = s;
            }
        } else if o.len() < 500 {
            o.push((s.0, s, 1));
        }
    }
    o.into_iter().filter(|g| g.2 >= least).map(|g| g.1).collect()
}

/// How far along `dir` from `p` the triangle is met.
fn hit(p: V, dir: V, t: &Tri) -> Option<f32> {
    let f = |v: V| v.map(|c| c as f64);
    let less = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let by = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let on = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (p, dir, a) = (f(p), f(dir), f(t[0]));
    let (e, g) = (less(f(t[1]), a), less(f(t[2]), a));
    let h = by(dir, g);
    let det = on(e, h);
    if det.abs() < 1e-14 {
        return None;
    }
    let s = less(p, a);
    let u = on(s, h) / det;
    let q = by(s, e);
    let v = on(dir, q) / det;
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0).then(|| (on(g, q) / det) as f32)
}
