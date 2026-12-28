//! Prints the file on paper, layer by layer, and notes what cannot work.
//!
//! The plate is a grid of small cells, and each cell knows how high plastic already reaches there. A new layer
//! either lies on that, hangs off something that does, or floats.

use crate::gcode::{Layer, Line, Print};

/// Size of a cell in mm. Smaller than a line of plastic is wide, so that lines side by side touch.
const CELL: f32 = 0.25;
/// Directions a body is weighed in when asking which way it falls.
const DIRS: usize = 16;
const NONE: u32 = u32::MAX;

/// The limits. Every one can be changed from the command line.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Plastic that hangs out this far with nothing under it, in mm: a warning, a failure.
    pub overhang: [f32; 2],
    /// The same between two supports.
    pub bridge: [f32; 2],
    /// Area that starts in mid-air, in mm2.
    pub floating: [f32; 2],
    /// Pull on the first layer when the nozzle pushes the top with 1 N, in MPa.
    pub grip: [f32; 2],
    /// Layers printed faster than this many seconds stay soft.
    pub cooling: f32,
    /// For models: walls thinner than this, in mm: a warning, a failure.
    pub wall: [f32; 2],
    /// For models: gaps narrower than this may close up, in mm.
    pub gap: f32,
    /// Plastic pushed in a second, in mm3.
    pub flow: f32,
    /// Ways through the air without pulling the plastic back.
    pub strings: f32,
}
impl Limits {
    pub fn of(material: &str) -> Self {
        let cooling = match material {
            m if m.starts_with("ABS") || m.starts_with("ASA") || m.starts_with("PC") => 2.0,
            _ => 3.0,
        };
        Limits {
            overhang: [3.0, 8.0],
            bridge: [40.0, 100.0],
            floating: [0.3, 2.0],
            grip: [1.2, 4.0],
            cooling,
            wall: [0.4, 0.1],
            gap: 0.25,
            flow: 40.0,
            strings: 20.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Warning,
    Failure,
}

#[derive(Clone, Debug)]
pub struct Finding {
    pub code: &'static str,
    pub level: Level,
    /// Counted from 1.
    pub layer: usize,
    pub z: f32,
    pub at: [f32; 2],
    /// What was measured, in `unit`.
    pub value: f32,
    pub unit: &'static str,
    pub text: String,
    pub fix: &'static str,
    /// How many places like this one it stands for.
    pub count: usize,
    /// The part it is on, where the file has several.
    pub part: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Report {
    pub findings: Vec<Finding>,
    /// x0, y0, z0, x1, y1, z1 of the plastic.
    pub size: [f32; 6],
    pub volume: f32,
    /// Separate things standing on the plate.
    pub bodies: usize,
}
impl Report {
    pub fn verdict(&self) -> &'static str {
        match self.findings.iter().map(|f| f.level).max() {
            None => "ok",
            Some(Level::Warning) => "risky",
            Some(Level::Failure) => "fail",
        }
    }
}

/// Something that stands on its own, as far as it has been printed.
#[derive(Clone)]
struct Body {
    /// Area on the plate and its first and second moments, in cells.
    foot: [f64; 6],
    /// How far the foot reaches each way.
    reach: [f32; DIRS],
    /// Volume, and volume times x and y.
    mass: [f64; 3],
    part: bool,
    /// The worst pull on its foot: MPa, layer.
    pull: (f32, usize, [f32; 2]),
    /// The first layer whose weight lies outside the foot.
    tips: Option<(usize, f32, [f32; 2])>,
}

/// Layers drawn at once, on all processors.
const BATCH: usize = 48;
const PARALLEL_LINES: usize = 20_000;

struct Grid {
    /// Cells in a row are 1 << shift.
    shift: u32,
    org: [f32; 2],
    /// Up to which height the plastic in each cell holds something. Support reaches over the gap above it.
    top: Vec<f32>,
    /// Which body reaches the top here, counted from 1.
    body: Vec<u32>,
}

/// One layer drawn on the grid.
#[derive(Default, Clone)]
struct Sheet {
    /// One bit for each cell: of the model, and of support.
    now: [Vec<u64>; 2],
    /// The rows in use.
    rows: [usize; 2],
    runs: Vec<Run>,
    links: Vec<u32>,
}

/// Cells side by side in one row of a layer: from, to (not included), and the patch they belong to.
#[derive(Clone, Copy)]
struct Run {
    from: u32,
    to: u32,
    patch: u32,
    /// The next run of the same patch.
    next: u32,
    /// Cells with nothing under them.
    hang: u32,
}

impl Grid {
    fn xy(&self, c: u32) -> [f32; 2] {
        [self.org[0] + ((c & ((1 << self.shift) - 1)) as f32 + 0.5) * CELL, self.org[1] + ((c >> self.shift) as f32 + 0.5) * CELL]
    }
    #[inline]
    fn around(&self, c: u32) -> [usize; 8] {
        let (c, w) = (c as usize, 1 << self.shift);
        // The grid has an empty rim, so that no cell in use is at its edge.
        [c - 1, c + 1, c - w, c + w, c - w - 1, c - w + 1, c + w - 1, c + w + 1]
    }
}

impl Sheet {
    #[inline]
    fn has(&self, c: usize) -> bool {
        (self.now[0][c / 64] | self.now[1][c / 64]) >> (c % 64) & 1 == 1
    }
    /// Covers the cells under one line of plastic, a row at a time.
    #[inline]
    fn draw(&mut self, l: &Line, org: [f32; 2], shift: u32) {
        let at = |v: [f32; 2]| [(v[0] - org[0]) / CELL - 0.5, (v[1] - org[1]) / CELL - 0.5];
        let (a, b) = (at(l.a), at(l.b));
        let (mut dx, mut dy) = (b[0] - a[0], b[1] - a[1]);
        // WASM's hypot is cheaper than branching on the line's direction here.
        let len = if cfg!(target_arch = "wasm32") {
            dx.hypot(dy)
        } else if dx == 0.0 {
            dy.abs()
        } else if dy == 0.0 {
            dx.abs()
        } else {
            dx.hypot(dy)
        }.max(1e-6);
        (dx, dy) = (dx / len, dy / len);
        // Never so thin that a slanted line falls apart.
        let half = (l.width / CELL / 2.0).max(0.71);
        let (reach, ends) = (half * dx.abs() + 0.5 * dy.abs(), 0.5);
        let (lo, hi) = ((a[1].min(b[1]) - reach).ceil() as usize, (a[1].max(b[1]) + reach) as usize);
        self.rows = [self.rows[0].min(lo), self.rows[1].max(hi)];
        let flat = |v: f32| if v.abs() < 1e-6 { 1e-6 } else { v };
        let (ix, iy) = (1.0 / flat(dx), 1.0 / flat(dy));
        let (across, slant) = (half * iy.abs(), dx * iy);
        let (middle, along, lean) = (a[0] + len / 2.0 * ix, (len / 2.0 + ends) * ix.abs(), dy * ix);
        let bits = &mut self.now[l.support as usize];
        for y in lo..=hi {
            // Between its two long sides, and between its two ends.
            let v = y as f32 - a[1];
            let (mid, far) = (a[0] + v * slant, middle - v * lean);
            let (x0, x1) = ((mid - across).max(far - along), (mid + across).min(far + along));
            // Up for the first and down for the last; both are above zero.
            let (x0, x1) = (x0 as usize + (x0 > x0 as usize as f32) as usize, x1 as usize);
            if x0 > x1 {
                continue;
            }
            let (x0, x1) = ((y << shift) + x0, (y << shift) + x1);
            let (i, j) = (x0 / 64, x1 / 64);
            let (first, last) = (!0u64 << (x0 % 64), !0u64 >> (63 - x1 % 64));
            if i == j {
                bits[i] |= first & last;
            } else {
                bits[i] |= first;
                bits[i + 1..j].fill(!0);
                bits[j] |= last;
            }
        }
    }
    /// The runs of this layer, with `patch` naming the first run each is connected to.
    fn link(&mut self, shift: u32) {
        let (out, parent) = (&mut self.runs, &mut self.links);
        out.clear();
        parent.clear();
        let (n, w) = (1usize << (shift - 6), 1u32 << shift);
        let mut above = 0..0;
        for y in self.rows[0]..=self.rows[1] {
            let begin = out.len();
            let mut open = None;
            let row = y * n..(y + 1) * n;
            let words = self.now[0][row.clone()].iter().zip(&self.now[1][row.clone()]);
            for (i, (&part, &support)) in row.zip(words) {
                let word = part | support;
                let mut at = 0;
                loop {
                    // The next change from empty to covered, or back.
                    let look = if open.is_some() { !word } else { word };
                    // `at` starts at zero and is only updated after the bounds check.
                    let k = at + (look >> at).trailing_zeros();
                    if k >= 64 {
                        break;
                    }
                    let c = (i * 64) as u32 + k;
                    match open.take() {
                        None => open = Some(c),
                        Some(from) => out.push(Run { from, to: c, patch: 0, next: NONE, hang: 0 }),
                    }
                    at = k;
                }
            }
            let mut k = above.start;
            for me in begin..out.len() {
                parent.push(me as u32);
                let (from, to) = (out[me].from - w, out[me].to - w);
                while k < above.end && out[k].to < from {
                    k += 1;
                }
                let mut j = k;
                while j < above.end && out[j].from <= to {
                    let (a, b) = (root(parent, me as u32), root(parent, j as u32));
                    parent[a.max(b) as usize] = a.min(b);
                    j += 1;
                }
            }
            above = begin..out.len();
        }
        // Backwards, so that `parent` can hold the run each patch was last seen in.
        for i in (0..out.len()).rev() {
            out[i].patch = root(parent, i as u32);
        }
        parent.fill(NONE);
        for i in (0..out.len()).rev() {
            let last = &mut parent[out[i].patch as usize];
            out[i].next = std::mem::replace(last, i as u32);
        }
    }
    fn fill(&mut self, lines: &[Line], g: (usize, [f32; 2], u32)) {
        if self.now[0].is_empty() {
            self.now = [vec![0; g.0 / 64], vec![0; g.0 / 64]];
        } else if self.rows[0] <= self.rows[1] {
            self.now.iter_mut().for_each(|b| b[self.rows[0] << (g.2 - 6)..(self.rows[1] + 1) << (g.2 - 6)].fill(0));
        }
        self.rows = [usize::MAX, 0];
        lines.iter().for_each(|k| self.draw(k, g.1, g.2));
        self.link(g.2);
    }
}

/// What is known of one connected patch of a layer.
#[derive(Clone, Copy)]
struct Patch {
    cells: u32,
    hang: u32,
    part: bool,
    body: u32,
    mass: [f64; 3],
}

pub fn check(p: &Print, lim: &Limits) -> Report {
    let mut size = [f32::MAX, f32::MAX, 0.0, f32::MIN, f32::MIN, 0.0];
    for l in &p.lines {
        for v in [l.a, l.b] {
            size = [size[0].min(v[0]), size[1].min(v[1]), 0.0, size[3].max(v[0]), size[4].max(v[1]), 0.0];
        }
    }
    size[5] = p.layers.iter().fold(0.0, |a, l| a.max(l.z));
    let mut found = Found { list: vec![], lim: *lim };
    let volume = p.layers.iter().map(|l| l.volume).sum();
    file_checks(p, &size, &mut found);
    let (w, h) = ((((size[3] - size[0]) / CELL) as usize + 16).next_power_of_two().max(64), ((size[4] - size[1]) / CELL) as usize + 16);
    if w * h > 1 << 26 {
        found.add("size", Level::Failure, 0, 0.0, [0.0; 2], (size[3] - size[0]).max(size[4] - size[1]), "mm", "the print is larger than any plate this can check".into(), "check the scale of the model");
        return Report { findings: found.list, size, volume, bodies: 0 };
    }
    let n = w * h;
    let shift = w.trailing_zeros();
    let mut g = Grid { shift, org: [size[0] - 8.0 * CELL, size[1] - 8.0 * CELL], top: vec![0.0; n], body: vec![0; n] };
    let dirs: [[f32; 2]; DIRS] = std::array::from_fn(|i| {
        let t = i as f32 * std::f32::consts::TAU / DIRS as f32;
        [t.cos(), t.sin()]
    });
    let (mut bodies, mut parent): (Vec<Body>, Vec<u32>) = (vec![], vec![]);
    let mut patches = vec![];
    // For each cell of a patch under study, the closest cell with something under it, or 0.
    let (mut near, mut group) = (vec![0; n], vec![]);
    // A cell too far out over nothing has a whole tile this wide around it without a hold.
    let tile = ((lim.overhang[0] / CELL / 1.42) as u32 + 1).ilog2();
    let mut tiles = vec![0u32; ((w >> tile) + 1) * ((h >> tile) + 1)];
    let mut stamp = 0;
    // Ways that may leave strings: how many, the longest of them, where.
    let (mut drag, mut threads) = (0, (0usize, 0f32, 0usize, [0f32; 2]));
    let mut soft = (0usize, f32::MAX, 0usize);
    // Jobs that never use a parallel batch need only one grid. Keep batch
    // drawing for the entire job if any batch is big enough to run in parallel.
    let serial = cfg!(target_arch = "wasm32") || p.layers.chunks(BATCH).all(|layers| {
        layers.last().unwrap().to - layers[0].from < PARALLEL_LINES
    });
    let mut sheets = vec![Sheet::default(); if serial { 1 } else { BATCH.min(p.layers.len()) }];
    let paper = (n, g.org, shift);
    for (n, l) in p.layers.iter().enumerate() {
        if !serial && n % BATCH == 0 {
            let layers = &p.layers[n..p.layers.len().min(n + BATCH)];
            draw_all(p, layers, &mut sheets, paper);
        }
        let lines = &p.lines[l.from..l.to];
        if lines.is_empty() {
            continue;
        }
        let sheet = if serial {
            // Serial checks can clear and reuse the same grid as each layer is consumed.
            let sheet = &mut sheets[0];
            sheet.fill(lines, paper);
            sheet
        } else {
            &mut sheets[n % BATCH]
        };
        let mut runs = std::mem::take(&mut sheet.runs);
        cool(n, l, lines[lines.len() / 2].a, &mut soft, &mut found);
        patches.clear();
        patches.resize(runs.len(), Patch { cells: 0, hang: 0, part: false, body: NONE, mass: [0.0; 3] });
        // What begins a hair above the plate still lands on it, but only the first layer is a foot.
        let first = l.bottom < 0.25 && l.z < p.layers[0].z + 0.005;
        let on = if l.bottom < 0.25 { f32::MIN } else { l.bottom - 0.04 - l.height * 0.25 };
        for r in &mut runs {
            let q = &mut patches[r.patch as usize];
            let (from, to) = (r.from as usize, r.to as usize);
            let (top, body) = (&g.top[from..to], &g.body[from..to]);
            let hang = top.iter().map(|&t| (t < on) as u32).sum::<u32>();
            // Support counts as 0.5 mm higher than it is.
            if let Some(i) = top.iter().position(|&t| t > l.z + 1.0) {
                let by = top[i] - l.z;
                found.add(
                    "hits-part",
                    Level::Failure,
                    n,
                    l.z,
                    g.xy(r.from + i as u32),
                    by,
                    "mm",
                    format!(
                        "the nozzle prints {by:.1} mm lower than plastic that is already there"
                    ),
                    "print the objects in another order, or further apart",
                );
            }
            r.hang = hang;
            q.hang += hang;
            // Nearly every run lies on one body all along.
            let mut last = 0;
            if hang == 0 && body.iter().fold(0, |a, &b| a | b ^ body[0]) == 0 {
                last = body[0];
            } else {
                for (&t, &b) in top.iter().zip(body) {
                    if t >= on && b != last {
                        if last != 0 {
                            q.body = join(&mut parent, &mut bodies, q.body, last - 1);
                        }
                        last = b;
                    }
                }
            }
            if last != 0 {
                q.body = join(&mut parent, &mut bodies, q.body, last - 1);
            }
            let (n, a, b) = ((to - from) as f64, g.xy(r.from), g.xy(r.to - 1));
            q.cells += r.to - r.from;
            q.part |= (from / 64..=(to - 1) / 64).any(|i| {
                let mask = if i == from / 64 { !0u64 << (from % 64) } else { !0 } & if i == (to - 1) / 64 { !0u64 >> (63 - (to - 1) % 64) } else { !0 };
                sheet.now[0][i] & mask != 0
            });
            q.mass = [q.mass[0] + n, q.mass[1] + n * (a[0] + b[0]) as f64 / 2.0, q.mass[2] + n * a[1] as f64];
        }
        let per_cell = l.volume as f64 / runs.iter().map(|r| (r.to - r.from) as f64).sum::<f64>().max(1.0);
        for k in 0..runs.len() {
            let q = patches[k];
            if q.cells == 0 {
                continue;
            }
            let mine = || std::iter::successors(Some(&runs[k]), |r| runs.get(r.next as usize));
            let cells = || mine().flat_map(|r| r.from..r.to);
            let area = q.cells as f32 * CELL * CELL;
            if q.part && q.hang == q.cells {
                let lv = if area >= lim.floating[1] { Some(Level::Failure) } else { (area >= lim.floating[0]).then_some(Level::Warning) };
                if let Some(lv) = lv {
                    let at = middle(&g, cells());
                    found.add("floating", lv, n, l.z, at, area, "mm2", format!("{area:.1} mm2 starts in mid-air, {:.1} mm above the plate", l.bottom), "turn on supports, or turn the model over");
                }
            } else if q.part && q.hang as f32 * CELL * CELL >= lim.overhang[0] * 0.4 {
                // Most of a layer hangs out by a cell or two, which is not worth a closer look.
                stamp += 1;
                let row = (w >> tile) + 1;
                let place = |c: u32| ((c >> shift >> tile) as usize * row, ((c & (w as u32 - 1)) >> tile) as usize);
                for r in mine() {
                    let (y, a) = place(r.from);
                    if r.hang == 0 {
                        tiles[y + a..=y + place(r.to - 1).1].fill(stamp);
                    } else {
                        (r.from..r.to).filter(|&c| g.top[c as usize] >= on).for_each(|c| tiles[y + place(c).1] = stamp);
                    }
                }
                let hanging = || mine().filter(|r| r.hang > 0).flat_map(|r| r.from..r.to).filter(|&c| g.top[c as usize] < on);
                let far = |c: u32| tiles[place(c).0 + place(c).1] != stamp;
                if hanging().any(far) {
                    for v in hanging().flat_map(|c| g.around(c)) {
                        if near[v] == 0 && g.top[v] >= on && sheet.has(v) {
                            near[v] = v as u32;
                            group.push(v as u32);
                        }
                    }
                    overhangs(&g, sheet, on, &mut near, &mut group, (n, l), p, &mut found);
                    group.drain(..).for_each(|c| near[c as usize] = 0);
                }
            }
            let me = if q.body != NONE {
                root(&mut parent, q.body)
            } else {
                parent.push(bodies.len() as u32);
                bodies.push(Body { foot: [0.0; 6], reach: [f32::MIN; DIRS], mass: [0.0; 3], part: false, pull: (0.0, 0, [0.0; 2]), tips: None });
                bodies.len() as u32 - 1
            };
            patches[k].body = me;
            let b = &mut bodies[me as usize];
            b.part |= q.part;
            b.mass.iter_mut().zip(q.mass).for_each(|(m, v)| *m += v * per_cell);
            if first && q.hang < q.cells {
                for r in mine() {
                    let (a, z, n) = (g.xy(r.from), g.xy(r.to - 1), (r.to - r.from) as f64);
                    let (x, y) = ((a[0] + z[0]) as f64 / 2.0, a[1] as f64);
                    // The sum of the squares of evenly spaced places around their middle.
                    let xx = n * x * x + (CELL * CELL) as f64 * n * (n * n - 1.0) / 12.0;
                    b.foot.iter_mut().zip([n, n * x, n * y, xx, n * y * y, n * x * y]).for_each(|(f, v)| *f += v);
                    b.reach.iter_mut().zip(&dirs).for_each(|(r, d)| *r = r.max((a[0] * d[0]).max(z[0] * d[0]) + a[1] * d[1]));
                }
            }
            if b.foot[0] > 0.0 {
                stand(b, l.z, n, &dirs);
            }
        }
        while let Some(&(at, a, b)) = p.drags.get(drag).filter(|d| d.0 as usize <= n) {
            drag += 1;
            let air = if at as usize == n {
                air(&g, sheet, a, b, h)
            } else {
                0.0
            };
            if air > 5.0 {
                threads.0 += 1;
                if air > threads.1 {
                    (threads.1, threads.2, threads.3) =
                        (air, n, [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]);
                }
            }
        }
        let support = lines.iter().any(|k| k.support);
        for r in &runs {
            let (from, to) = (r.from as usize, r.to as usize);
            g.top[from..to].fill(l.z);
            g.body[from..to].fill(patches[r.patch as usize].body + 1);
            for c in if support { from..to } else { 0..0 } {
                if sheet.now[0][c / 64] >> (c % 64) & 1 == 0 {
                    g.top[c] = l.z + 0.56 - l.height * 0.25;
                }
            }
        }
        sheet.runs = runs;
    }
    if threads.0 as f32 >= lim.strings {
        let (count, far, n, at) = threads;
        found.add("stringing", Level::Warning, n, p.layers[n].z, at, count as f32, "ways", format!("{count} ways through the air, up to {far:.0} mm, without pulling the plastic back: expect strings"), "turn on retraction, also when crossing walls");
    }
    let roots: Vec<_> = (0..bodies.len())
        .filter(|&i| parent[i] == i as u32 && bodies[i].foot[0] > 0.0)
        .collect();
    for &i in &roots {
        let b = &bodies[i];
        let what = if b.part { "the part" } else { "a support" };
        if let Some((n, by, at)) = b.tips {
            let lv = if b.part { Level::Failure } else { Level::Warning };
            found.add("tips-over", lv, n, p.layers[n].z, at, by, "mm", format!("{what} tips over at {:.0} mm: its weight is {by:.1} mm outside its foot", p.layers[n].z), "add supports or a brim, or lay the model down");
        }
        let (pull, n, at) = b.pull;
        if pull >= lim.grip[0] {
            let lv = if pull >= lim.grip[1] && b.part { Level::Failure } else { Level::Warning };
            let area = b.foot[0] as f32 * CELL * CELL;
            found.add("weak-grip", lv, n, p.layers[n].z, at, pull, "MPa", format!("{what} is {:.0} mm tall on a foot of {area:.0} mm2 and may be knocked off the plate", p.layers[n].z), "add a brim, print slower near the top, or lay the model down");
        }
    }
    found.list.sort_by(|a, b| b.level.cmp(&a.level).then(a.z.total_cmp(&b.z)));
    Report { findings: found.list, size, volume, bodies: roots.iter().filter(|&&i| bodies[i].part).count() }
}

/// Nozzle temperatures that a filament is sold for, with room on both sides. Rules of thumb.
const HEAT: [(&str, f32, f32); 8] = [
    ("PLA", 175.0, 250.0),
    ("PETG", 205.0, 280.0),
    ("PCTG", 220.0, 290.0),
    ("ABS", 210.0, 285.0),
    ("ASA", 210.0, 285.0),
    ("TPU", 180.0, 260.0),
    ("PC", 235.0, 330.0),
    ("PVA", 170.0, 235.0),
];

/// How far a way leads through air: over cells that are empty all the way down. Between the lines of an infill a string does no harm.
fn air(g: &Grid, sheet: &Sheet, a: [f32; 2], b: [f32; 2], rows: usize) -> f32 {
    let long = (b[0] - a[0]).hypot(b[1] - a[1]);
    let steps = (long / CELL).min(4000.0) as usize;
    let free = (0..=steps)
        .filter(|&i| {
            let t = i as f32 / steps.max(1) as f32;
            let (x, y) = (
                (a[0] + (b[0] - a[0]) * t - g.org[0]) / CELL,
                (a[1] + (b[1] - a[1]) * t - g.org[1]) / CELL,
            );
            if x < 0.0 || y < 0.0 || x >= (1u32 << g.shift) as f32 || y >= rows as f32 {
                return true;
            }
            let c = ((y as usize) << g.shift) + x as usize;
            !sheet.has(c) && g.top[c] == 0.0
        })
        .count();
    long * free as f32 / (steps + 1) as f32
}

/// Is what hangs here laid like an arc or wave overhang: slowly, each line along plastic that is already there?
fn by_waves(g: &Grid, on: f32, near: &[u32], group: &[u32], p: &Print, l: &Layer) -> bool {
    let from = p.slow.partition_point(|s| s[1] <= l.from);
    let slow = || {
        p.slow[from..]
            .iter()
            .take_while(|s| s[0] < l.to)
            .flat_map(|s| p.lines[s[0].max(l.from)..s[1].min(l.to)].iter())
    };
    if slow().next().is_none() {
        return false;
    }
    let mut held: std::collections::HashSet<u32> = group
        .iter()
        .copied()
        .filter(|&c| near[c as usize] == c)
        .collect();
    let hanging = group.len() - held.len();
    let (w, mut wet) = (1i64 << g.shift, std::collections::VecDeque::new());
    // The longest way with nothing at its side.
    let (mut alone, mut worst, mut all, mut way, mut last) =
        (0f32, 0f32, 0usize, 0f32, [f32::NAN; 2]);
    for k in slow() {
        if k.a != last {
            // Another line: all of the one before has set.
            held.extend(wet.drain(..).map(|x: (f32, u32)| x.1));
            alone = 0.0;
        }
        last = k.b;
        let long = (k.b[0] - k.a[0]).hypot(k.b[1] - k.a[1]);
        let steps = (long / CELL).ceil().max(1.0) as usize;
        for i in 0..steps {
            let t = (i as f32 + 0.5) / steps as f32;
            way += long / steps as f32;
            // What lies more than 3 mm behind the nozzle has set; what is closer cannot hold the line it belongs to.
            while wet.front().is_some_and(|x| x.0 < way - 3.0) {
                held.insert(wet.pop_front().unwrap().1);
            }
            let (x, y) = (
                (k.a[0] + (k.b[0] - k.a[0]) * t - g.org[0]) / CELL,
                (k.a[1] + (k.b[1] - k.a[1]) * t - g.org[1]) / CELL,
            );
            let c = ((y as i64) << g.shift) + x as i64;
            if g.top[c as usize] < on {
                all += 1;
                let touches = (-2i64..=2).any(|dy| {
                    (-2i64..=2).any(|dx| {
                        dx * dx + dy * dy < 6 && held.contains(&((c + dy * w + dx) as u32))
                    })
                });
                alone = if touches {
                    0.0
                } else {
                    alone + long / steps as f32
                };
                worst = worst.max(alone);
            }
            for d in [0, -1, 1, -w, w] {
                wet.push_back((way, (c + d) as u32));
            }
        }
    }
    // Lines are about 0.4 mm wide, so a filled patch has a cell of the way for every 1.6 cells.
    worst < 3.0 && all as f32 > hanging as f32 * 0.4
}

/// What the file alone tells: temperatures, the plate, layer heights.
fn file_checks(p: &Print, size: &[f32; 6], found: &mut Found) {
    let corner = [size[0], size[1]];
    if let Some(why) = &p.cut {
        let last = p.layers.len() - 1;
        found.add(
            "cut-off",
            Level::Failure,
            last,
            p.layers[last].z,
            corner,
            p.layers[last].z,
            "mm",
            format!("the file stops early: {why}"),
            "export or copy the file again",
        );
    }
    for (line, what) in &p.changes {
        found.list.push(Finding {
            code: "changes-printer",
            level: Level::Warning,
            layer: 1,
            z: 0.0,
            at: corner,
            value: *line as f32,
            unit: "line",
            text: format!("line {line}: {what}"),
            fix: "take the line out unless you want that with every print",
            count: 1,
            part: None,
        });
    }
    if let Some((line, z)) = p.below {
        found.add(
            "below-plate",
            Level::Failure,
            0,
            0.0,
            corner,
            -z,
            "mm",
            format!("line {line} prints {:.2} mm below the plate", -z),
            "check the start of the file and the Z offset",
        );
    }
    if let Some((_, lo, hi)) = HEAT
        .iter()
        .find(|h| p.material.starts_with(h.0))
        .filter(|_| p.heat[1] > 0.0)
    {
        let out = if p.heat[0] < *lo {
            Some((p.heat[0], "too cool: layers will not stick well"))
        } else {
            (p.heat[1] > *hi).then_some((p.heat[1], "too hot: it will ooze or burn"))
        };
        if let Some((t, why)) = out {
            found.add("temperature", Level::Warning, 0, 0.0, corner, t, "C", format!("{t:.0} C is unusual for {}, {why}", p.material), "use what the maker of the filament says, or choose the right filament in the slicer");
        }
    }
    let most = p.most_flow.map_or(found.lim.flow, |f| f * 1.25);
    if p.flow.0 > most {
        let n = p.flow.1;
        found.add(
            "flow",
            Level::Warning,
            n,
            p.layers[n].z,
            p.lines[p.layers[n].from].a,
            p.flow.0,
            "mm3/s",
            format!(
                "up to {:.0} mm3 of plastic a second is more than {} can melt",
                p.flow.0,
                if p.most_flow.is_some() {
                    "the filament's setting says it"
                } else {
                    "most nozzles"
                }
            ),
            "print slower, or with thinner or narrower lines",
        );
    }
    if let Some(fan) = p.fan.filter(|_| p.layers.len() > 10) {
        if p.material == "PLA" && fan < 0.01 {
            found.add(
                "fan",
                Level::Warning,
                3,
                p.layers[3].z,
                corner,
                0.0,
                "%",
                "PLA is printed without its fan, so ledges and small parts stay soft".into(),
                "turn the part fan on after the first layers",
            );
        } else if (p.material.starts_with("ABS") || p.material.starts_with("ASA")) && fan > 0.7 {
            found.add(
                "fan",
                Level::Warning,
                3,
                p.layers[3].z,
                corner,
                fan * 100.0,
                "%",
                format!(
                    "{} is printed with the fan at {:.0}% on average, and may split or warp",
                    p.material,
                    fan * 100.0
                ),
                "run the fan slowly or not at all, except on bridges",
            );
        }
    }
    if let Some((line, t)) = p.cold {
        found.add("cold", Level::Failure, 0, 0.0, [size[0], size[1]], t, "C", format!("line {line} pushes plastic with the nozzle set to {t:.0} C"), "set the nozzle temperature before the first printing move");
    }
    if let Some(b) = p.bed {
        let out = (b[0] - size[0]).max(b[1] - size[1]).max(size[3] - b[2]).max(size[4] - b[3]);
        if out > 0.5 {
            found.add("off-plate", Level::Failure, 0, 0.0, [size[0], size[1]], out, "mm", format!("the print goes {out:.1} mm past the edge of the plate"), "move or shrink the model, or choose the right printer");
        }
    }
    let first = &p.layers[0];
    if first.bottom > 0.25 {
        found.add("first-layer", Level::Failure, 0, first.z, p.lines[0].a, first.z, "mm", format!("the first layer is printed {:.2} mm above the plate", first.bottom), "drop the model onto the plate and slice again");
    }
    if let Some(d) = p.nozzle {
        let (n, l) = p.layers.iter().enumerate().skip(1).max_by(|a, b| a.1.height.total_cmp(&b.1.height)).unwrap_or((0, first));
        if l.height > d * 0.85 {
            found.add("thick-layer", Level::Warning, n, l.z, p.lines[l.from.min(p.lines.len() - 1)].a, l.height, "mm", format!("layers of {:.2} mm are too thick for a {d} mm nozzle and will not stick well", l.height), "keep layers under 80% of the nozzle's width");
        }
    }
}

/// Notes runs of small, quick layers, which stay soft.
fn cool(n: usize, l: &Layer, at: [f32; 2], run: &mut (usize, f32, usize), found: &mut Found) {
    if l.seconds < found.lim.cooling && n > 0 && l.volume > 0.05 {
        run.0 += 1;
        run.1 = run.1.min(l.seconds);
        if run.0 >= 5 {
            let (quick, count) = (run.1, run.0);
            if count == 5 {
                run.2 = found.list.len();
                found.add("too-quick", Level::Warning, n, l.z, at, quick, "s", String::new(), "set a minimum layer time, or print two copies at once");
            }
            if let Some(f) = found.list.get_mut(run.2) {
                f.value = quick;
                f.count = count;
                f.text = format!("{count} layers in a row take under {:.0} s each (down to {quick:.1} s) and stay soft", found.lim.cooling);
            }
        }
    } else {
        *run = (0, f32::MAX, 0);
    }
}

/// Measures how far a patch of a layer hangs out over nothing, starting from the held cells in `group`.
#[allow(clippy::too_many_arguments)]
fn overhangs(
    g: &Grid,
    sheet: &Sheet,
    on: f32,
    near: &mut [u32],
    group: &mut Vec<u32>,
    (n, l): (usize, &Layer),
    p: &Print,
    found: &mut Found,
) {
    // Spread from the cells that are held; each cell keeps the one it was reached from.
    let mask = (1i32 << g.shift) - 1;
    // Squared, in cells.
    let dist = |a: u32, b: u32| {
        let (a, b) = (a as i32, b as i32);
        let (x, y) = ((a & mask) - (b & mask), (a >> g.shift) - (b >> g.shift));
        x as i64 * x as i64 + y as i64 * y as i64
    };
    let (mut i, mut far) = (0, (0, NONE));
    while i < group.len() {
        let c = group[i];
        i += 1;
        let from = near[c as usize];
        for v in g.around(c) {
            if near[v] == 0 && g.top[v] < on && sheet.has(v) {
                near[v] = from;
                let d = dist(v as u32, from);
                if d > far.0 {
                    far = (d, v as u32);
                }
                group.push(v as u32);
            }
        }
    }
    if far.1 == NONE {
        return;
    }
    // The way it was reached may not be the shortest.
    let far = ((group.iter().filter(|&&c| near[c as usize] == c).fold(far.0, |d, &c| d.min(dist(far.1, c))) as f32).sqrt() * CELL, far.1);
    if far.0 < found.lim.overhang[0] {
        return;
    }
    if by_waves(g, on, near, group, p, l) {
        return;
    }
    // Held on two sides it is a bridge: look at which way the held cells around it lie.
    let o = g.xy(far.1);
    let mut sides = 0u64;
    for &c in group.iter().filter(|&&c| near[c as usize] == c) {
        let v = g.xy(c);
        if (v[0] - o[0]).hypot(v[1] - o[1]) < far.0 * 2.5 {
            let t = (v[1] - o[1]).atan2(v[0] - o[0]) / std::f32::consts::TAU + 0.5;
            sides |= 1 << ((t * 64.0) as u32).min(63);
        }
    }
    // The widest gap without a held cell, out of 64. A straight edge as far away as this looks leaves 40 or more.
    let (mut gap, mut widest) = (0, 0);
    for i in 0..128 {
        gap = if sides >> (i % 64) & 1 == 1 { 0 } else { gap + 1 };
        widest = widest.max(gap);
    }
    let lv = |v: f32, lim: [f32; 2]| if v >= lim[1] { Some(Level::Failure) } else { (v >= lim[0]).then_some(Level::Warning) };
    if widest < 38 {
        let span = far.0 * 2.0;
        if let Some(lv) = lv(span, found.lim.bridge) {
            found.add("long-bridge", lv, n, l.z, o, span, "mm", format!("a bridge of about {span:.0} mm has nothing under it and will sag"), "add supports, or turn the model");
        }
    } else if let Some(lv) = lv(far.0, found.lim.overhang) {
        found.add("overhang", lv, n, l.z, o, far.0, "mm", format!("a ledge sticks out {:.1} mm with nothing under it", far.0), "turn on supports, or turn the model over");
    }
}

/// Draws a batch of layers, each on its own sheet.
fn draw_all(p: &Print, layers: &[Layer], sheets: &mut [Sheet], paper: (usize, [f32; 2], u32)) {
    let work = |(s, l): (&mut Sheet, &Layer)| s.fill(&p.lines[l.from..l.to], paper);
    let lines = layers.last().map_or(0, |l| l.to) - layers[0].from;
    let workers = if lines < PARALLEL_LINES { 1 } else { std::thread::available_parallelism().map_or(1, |n| n.get()) };
    let jobs = std::sync::Mutex::new(sheets.iter_mut().zip(layers));
    let run = || {
        loop {
            let Some(j) = jobs.lock().unwrap().next() else { break };
            work(j);
        }
    };
    if workers == 1 {
        return run();
    }
    std::thread::scope(|s| (0..workers).for_each(|_| drop(s.spawn(run))));
}

fn middle(g: &Grid, cells: impl Iterator<Item = u32> + Clone) -> [f32; 2] {
    let (n, x, y) = cells.clone().fold((0f32, 0f32, 0f32), |s, c| (s.0 + 1.0, s.1 + g.xy(c)[0], s.2 + g.xy(c)[1]));
    // The middle of a ring is empty: take the cell closest to it.
    let d = |c: &u32| (g.xy(*c)[0] - x / n).hypot(g.xy(*c)[1] - y / n);
    cells.min_by(|a, b| d(a).total_cmp(&d(b))).map_or([0.0; 2], |c| g.xy(c))
}

fn root(parent: &mut [u32], mut i: u32) -> u32 {
    while parent[i as usize] != i {
        parent[i as usize] = parent[parent[i as usize] as usize];
        i = parent[i as usize];
    }
    i
}

/// Two bodies that grow together stand on both feet from then on.
fn join(parent: &mut [u32], bodies: &mut [Body], a: u32, b: u32) -> u32 {
    let b = root(parent, b);
    if a == NONE || a == b {
        return b;
    }
    let (a, b) = (a.min(b), a.max(b));
    parent[b as usize] = a;
    let o = bodies[b as usize].clone();
    let m = &mut bodies[a as usize];
    m.foot.iter_mut().zip(o.foot).for_each(|(x, y)| *x += y);
    m.mass.iter_mut().zip(o.mass).for_each(|(x, y)| *x += y);
    m.reach.iter_mut().zip(o.reach).for_each(|(x, y)| *x = x.max(y));
    m.part |= o.part;
    if o.pull.0 > m.pull.0 {
        m.pull = o.pull;
    }
    m.tips = m.tips.or(o.tips);
    a
}

/// Does a body stand, at this height?
fn stand(b: &mut Body, z: f32, n: usize, dirs: &[[f32; 2]; DIRS]) {
    let com = [(b.mass[1] / b.mass[0]) as f32, (b.mass[2] / b.mass[0]) as f32];
    let a = b.foot[0];
    let mid = [b.foot[1] / a, b.foot[2] / a];
    let s = [b.foot[3] / a - mid[0] * mid[0], b.foot[4] / a - mid[1] * mid[1], b.foot[5] / a - mid[0] * mid[1]];
    let cell = (CELL * CELL) as f64;
    let mut worst = 0f32;
    for (d, &reach) in dirs.iter().zip(&b.reach) {
        let out = com[0] * d[0] + com[1] * d[1] - reach;
        if out > 0.2 && b.tips.is_none() {
            b.tips = Some((n, out, com));
        }
        // Bending of the foot: moment / (second moment of area / distance to its edge).
        let (x, y) = (d[0] as f64, d[1] as f64);
        let i = (s[0] * x * x + s[1] * y * y + 2.0 * s[2] * x * y + cell / 12.0) * a * cell;
        let edge = (reach + CELL / 2.0) as f64 - mid[0] * x - mid[1] * y;
        worst = worst.max((z as f64 * edge / i) as f32);
    }
    if worst > b.pull.0 && z > 5.0 {
        b.pull = (worst, n, com);
    }
}

struct Found {
    list: Vec<Finding>,
    lim: Limits,
}
impl Found {
    /// Notes a finding, or counts it with one like it close by and keeps the worse of the two.
    #[allow(clippy::too_many_arguments)]
    fn add(&mut self, code: &'static str, level: Level, layer: usize, z: f32, at: [f32; 2], value: f32, unit: &'static str, text: String, fix: &'static str) {
        let new = Finding { code, level, layer: layer + 1, z, at, value, unit, text, fix, count: 1, part: None };
        let close = |f: &&mut Finding| f.code == code && (f.z - z).abs() < 3.0 && (f.at[0] - at[0]).hypot(f.at[1] - at[1]) < 15.0;
        match self.list.iter_mut().rev().take(64).find(close) {
            Some(f) => {
                let count = f.count + 1;
                if value > f.value {
                    *f = new;
                }
                f.count = count;
            }
            None => self.list.push(new),
        }
    }
}
