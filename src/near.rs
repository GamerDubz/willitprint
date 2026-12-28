//! Two parts next to each other: how deep one is in the other, and how wide the gap between them is.

use crate::model::{Part, Tri, V, cross, dot, sub};

fn at(a: V, d: V, k: f32) -> V {
    std::array::from_fn(|i| a[i] + d[i] * k)
}

struct Node {
    b: [V; 2],
    /// The first triangle of a leaf, or the second child; the first child is next in the list.
    at: u32,
    n: u32,
}

/// A part made ready for asking what is near it and inside it.
pub struct Body {
    tris: Vec<Tri>,
    nodes: Vec<Node>,
    /// Points spread over the surface, and the way it looks there.
    points: Vec<(V, V)>,
    pub bounds: [V; 2],
    /// Without holes in its skin; only then is there an inside.
    pub closed: bool,
}

/// Points looked at on a part.
const POINTS: f64 = 4000.0;

fn around<'a>(t: impl Iterator<Item = &'a Tri>) -> [V; 2] {
    t.flatten().fold([[f32::MAX; 3], [f32::MIN; 3]], |b, v| [std::array::from_fn(|k| b[0][k].min(v[k])), std::array::from_fn(|k| b[1][k].max(v[k]))])
}
fn apart(a: &[V; 2], b: &[V; 2], by: f32) -> bool {
    (0..3).any(|k| a[0][k] > b[1][k] + by || b[0][k] > a[1][k] + by)
}

impl Body {
    pub fn new(p: &Part) -> Body {
        let mut tris = p.tris.clone();
        let mut nodes = vec![];
        fn grow(t: &mut [Tri], from: usize, nodes: &mut Vec<Node>) {
            let (b, me) = (around(t.iter()), nodes.len());
            nodes.push(Node { b, at: from as u32, n: t.len() as u32 });
            if t.len() <= 4 {
                return;
            }
            let far = sub(b[1], b[0]);
            let k = (0..3).max_by(|&i, &j| far[i].total_cmp(&far[j])).unwrap();
            let half = t.len() / 2;
            t.select_nth_unstable_by(half, |a, b| (a[0][k] + a[1][k] + a[2][k]).total_cmp(&(b[0][k] + b[1][k] + b[2][k])));
            let (l, r) = t.split_at_mut(half);
            grow(l, from, nodes);
            (nodes[me].at, nodes[me].n) = (nodes.len() as u32, 0);
            grow(r, from + half, nodes);
        }
        grow(&mut tris, 0, &mut nodes);
        let side = |t: &Tri| {
            let c = cross(sub(t[1], t[0]), sub(t[2], t[0]));
            let long = dot(c, c).sqrt();
            (c.map(|v| v / long.max(1e-20)), long as f64 / 2.0)
        };
        let share = p.tris.iter().map(|t| side(t).1).sum::<f64>() / POINTS;
        let (mut points, mut sum, mut n) = (vec![], share / 2.0, 0u32);
        for t in &p.tris {
            let (way, area) = side(t);
            sum += area;
            while sum >= share && share > 0.0 {
                sum -= share;
                n += 1;
                let (mut u, mut v) = ((n as f64 * 0.754_877_666).fract() as f32, (n as f64 * 0.569_840_29).fract() as f32);
                if u + v > 1.0 {
                    (u, v) = (1.0 - u, 1.0 - v);
                }
                points.push((at(at(t[0], sub(t[1], t[0]), u), sub(t[2], t[0]), v), way));
            }
        }
        Body { bounds: nodes[0].b, points, closed: open_edges(&p.tris).is_empty(), tris, nodes }
    }

    fn walk(&self, mut want: impl FnMut(&[V; 2]) -> bool, mut f: impl FnMut(&Tri)) {
        let mut todo = vec![0u32];
        while let Some(i) = todo.pop() {
            let n = &self.nodes[i as usize];
            if !want(&n.b) {
                continue;
            }
            if n.n == 0 && self.tris.len() > 4 {
                todo.extend([n.at, i + 1]);
            } else {
                self.tris[n.at as usize..(n.at + n.n) as usize].iter().for_each(&mut f);
            }
        }
    }

    /// Where the line from a along d goes through the surface, up to `most` times d: how far, and out (1) or in (-1).
    fn cross(&self, a: V, d: V, most: f32) -> Vec<(f32, i32)> {
        let mut o = vec![];
        let hit = |b: &[V; 2]| {
            let (mut lo, mut hi) = (0f32, most);
            for k in 0..3 {
                if d[k].abs() < 1e-12 {
                    if a[k] < b[0][k] || a[k] > b[1][k] {
                        return false;
                    }
                } else {
                    let (p, q) = ((b[0][k] - a[k]) / d[k], (b[1][k] - a[k]) / d[k]);
                    (lo, hi) = (lo.max(p.min(q) - 1e-5), hi.min(p.max(q) + 1e-5));
                }
            }
            lo <= hi
        };
        self.walk(hit, |t| {
            let (e, f) = (sub(t[1], t[0]), sub(t[2], t[0]));
            let p = cross(d, f);
            let det = dot(e, p);
            if det.abs() < 1e-12 {
                return;
            }
            let s = sub(a, t[0]);
            let u = dot(s, p) / det;
            let q = cross(s, e);
            let (v, w) = (dot(d, q) / det, dot(f, q) / det);
            if u >= 0.0 && v >= 0.0 && u + v <= 1.0 && (0.0..=most).contains(&w) {
                o.push((w, if dot(cross(e, f), d) > 0.0 { 1 } else { -1 }));
            }
        });
        o
    }
    fn inside(&self, p: V) -> bool {
        // A line that meets an edge may count it twice, so another must say the same.
        let through = |d: V| self.cross(p, d, f32::MAX).iter().map(|h| h.1).sum::<i32>() != 0;
        self.closed && !(0..3).any(|k| p[k] < self.bounds[0][k] || p[k] > self.bounds[1][k]) && through([0.071_3, 0.043_7, 1.0]) && through([1.0, -0.057_9, 0.091_1])
    }
    /// How far the surface is from a point; `most` if that is farther.
    pub fn near(&self, p: V, most: f32) -> f32 {
        let best = std::cell::Cell::new(most * most);
        let out = |b: &[V; 2]| (0..3).map(|k| (b[0][k] - p[k]).max(p[k] - b[1][k]).max(0.0).powi(2)).sum::<f32>() < best.get();
        self.walk(out, |t| best.set(best.get().min(away(p, t))));
        best.get().sqrt()
    }
}

/// The square of the distance from a point to a triangle.
fn away(p: V, t: &Tri) -> f32 {
    let line = |a: V, b: V| {
        let d = sub(b, a);
        let q = sub(p, at(a, d, (dot(sub(p, a), d) / dot(d, d).max(1e-20)).clamp(0.0, 1.0)));
        dot(q, q)
    };
    let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
    let nn = dot(n, n);
    if nn > 1e-20 && (0..3).all(|k| dot(cross(sub(t[(k + 1) % 3], t[k]), sub(p, t[k])), n) >= 0.0) {
        return dot(n, sub(p, t[0])).powi(2) / nn;
    }
    line(t[0], t[1]).min(line(t[1], t[2])).min(line(t[2], t[0]))
}

/// Edges that do not have as many faces on one side as on the other: the triangle and which side of it.
pub fn open_edges(tris: &[Tri]) -> Vec<(usize, usize)> {
    let name = |v: V| v.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, c| {
        let h = (h ^ (c + 0.0).to_bits() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        h ^ h >> 29
    });
    let mut edges: Vec<(u64, u64, i8, u32)> = vec![];
    for (i, t) in tris.iter().enumerate() {
        let n = t.map(name);
        for k in 0..3 {
            let (a, b) = (n[k], n[(k + 1) % 3]);
            if a != b {
                edges.push((a.min(b), a.max(b), if a < b { 1 } else { -1 }, i as u32 * 3 + k as u32));
            }
        }
    }
    edges.sort_unstable();
    edges.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)).filter(|g| g.iter().map(|e| e.2 as i32).sum::<i32>() != 0).map(|g| (g[0].3 as usize / 3, g[0].3 as usize % 3)).collect()
}

/// What the surface of a part is like, as Sculptis reports it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Skin {
    pub triangles: usize,
    /// Pieces that do not touch each other.
    pub pieces: usize,
    /// Holes that go right through; only told of a closed surface.
    pub holes: Option<usize>,
    /// Edges where the surface does not close.
    pub open: usize,
    /// Edges that more than two faces share.
    pub shared: usize,
    /// mm2
    pub area: f32,
    /// A piece that is inside out and not a hollow in another: a slicer leaves it out. Its place.
    pub turned: Option<V>,
}

pub fn skin(tris: &[Tri]) -> Skin {
    let mut o = Skin { triangles: tris.len(), ..Default::default() };
    // Corners by number, alike ones the same.
    let mut order: Vec<([u32; 3], u32)> = tris.iter().flatten().enumerate().map(|(i, v)| (v.map(|c| (c + 0.0).to_bits()), i as u32)).collect();
    order.sort_unstable();
    let mut id = vec![0u32; order.len()];
    let mut n = 0u32;
    for (k, w) in order.iter().enumerate() {
        n += (k > 0 && order[k - 1].0 != w.0) as u32;
        id[w.1 as usize] = n;
    }
    let corners = n as usize + !order.is_empty() as usize;
    drop(order);
    let mut up: Vec<u32> = (0..corners as u32).collect();
    fn root(up: &mut [u32], mut i: u32) -> u32 {
        while up[i as usize] != i {
            up[i as usize] = up[up[i as usize] as usize];
            i = up[i as usize];
        }
        i
    }
    let mut edges = Vec::with_capacity(id.len());
    for t in id.as_chunks::<3>().0 {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            if a != b {
                edges.push((a.min(b), a.max(b), a > b));
                let (x, y) = (root(&mut up, a), root(&mut up, b));
                up[x as usize] = y;
            }
        }
    }
    edges.sort_unstable();
    let mut count = 0i64;
    for g in edges.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
        count += 1;
        o.open += (2 * g.iter().filter(|e| e.2).count() != g.len()) as usize;
        o.shared += (g.len() > 2) as usize;
    }
    // Volume and box of every piece.
    let mut pieces: Vec<Option<(f64, V)>> = vec![None; corners];
    let mut faces = 0i64;
    for (t, c) in tris.iter().zip(id.as_chunks::<3>().0) {
        faces += (c[0] != c[1] && c[1] != c[2] && c[2] != c[0]) as i64;
        let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
        o.area += dot(n, n).sqrt() / 2.0;
        let p = pieces[root(&mut up, c[0]) as usize].get_or_insert((0.0, t[0]));
        let far = p.1;
        p.0 += dot(sub(t[0], far), cross(sub(t[1], far), sub(t[2], far))) as f64;
    }
    o.pieces = pieces.iter().flatten().count();
    if o.open == 0 {
        o.holes = Some(((2 * o.pieces as i64 - (corners as i64 - count + faces)) / 2).max(0) as usize);
        if o.pieces > 1 && pieces.iter().flatten().any(|p| p.0 < 0.0) {
            let mut boxes = vec![[[f32::MAX; 3], [f32::MIN; 3]]; corners];
            for (t, c) in tris.iter().zip(id.as_chunks::<3>().0) {
                let b = &mut boxes[root(&mut up, c[0]) as usize];
                let a = around(std::iter::once(t));
                *b = [std::array::from_fn(|k| b[0][k].min(a[0][k])), std::array::from_fn(|k| b[1][k].max(a[1][k]))];
            }
            let all: Vec<_> = pieces.iter().zip(&boxes).filter_map(|(p, b)| p.map(|p| (p.0, *b))).collect();
            let holds = |a: &[V; 2], b: &[V; 2]| (0..3).all(|k| a[0][k] <= b[0][k] && a[1][k] >= b[1][k]);
            o.turned = all.iter().find(|p| p.0 < 0.0 && !all.iter().any(|q| q.0 > 0.0 && holds(&q.1, &p.1))).map(|p| p.1[0]);
        }
    }
    o
}

/// How two parts lie to each other.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pair {
    /// How deep one is in the other, in mm.
    pub overlap: f32,
    /// The gap between faces that look at each other, in mm for each side; faces that touch do not count.
    pub gap: Option<f32>,
    /// Faces touch.
    pub touch: bool,
    pub at: V,
}

/// Gaps wider than this are no fit.
const WIDE: f32 = 1.0;
/// Closer than this is touching.
const TOUCH: f32 = 0.02;

pub fn pair(a: &Body, b: &Body) -> Pair {
    let mut o = Pair::default();
    if apart(&a.bounds, &b.bounds, WIDE) {
        return o;
    }
    let mut gaps: Vec<(f32, V)> = vec![];
    for (a, b) in [(a, b), (b, a)] {
        for &(p, n) in &a.points {
            if (0..3).any(|k| p[k] < b.bounds[0][k] - WIDE || p[k] > b.bounds[1][k] + WIDE) {
                continue;
            }
            if b.inside(p) {
                let deep = b.near(p, 1e9);
                if deep > o.overlap {
                    (o.overlap, o.at) = (deep, p);
                }
            } else if let Some(d) = b.cross(at(p, n, -TOUCH), n, WIDE + TOUCH).into_iter().filter(|h| h.1 < 0).map(|h| (h.0 - TOUCH).max(0.0)).min_by(f32::total_cmp) {
                if d < TOUCH { o.touch = true } else { gaps.push((d, p)) }
            }
        }
    }
    // The narrowest gap that is not a mere corner.
    gaps.sort_by(|a, b| a.0.total_cmp(&b.0));
    if gaps.len() >= 8 {
        let (d, p) = gaps[gaps.len() / 20];
        o.gap = Some(d);
        if o.overlap < TOUCH {
            o.at = p;
        }
    }
    if o.overlap < TOUCH {
        o.overlap = 0.0;
    }
    o
}
