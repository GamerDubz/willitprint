//! What is known of printers and of how parts fit: plates, nozzles and clearances. None of it is needed to check a file.

use crate::json::Json;

#[derive(Clone, Debug, PartialEq)]
pub struct Printer {
    pub key: String,
    pub name: String,
    /// How far it prints along x, y and z, in mm.
    pub bed: [f32; 3],
    pub nozzle: f32,
    /// The thinnest and thickest layers its maker allows.
    pub layers: Option<[f32; 2]>,
    /// A corner of the plate that must stay free: x0, y0, x1, y1.
    pub closed: Option<[f32; 4]>,
}

type Known = (&'static str, &'static str, [f32; 3], Option<[f32; 2]>, Option<[f32; 4]>);
const THIN: Option<[f32; 2]> = Some([0.08, 0.28]);
/// From the makers' presets in Bambu Studio, ElegooSlicer and PrusaSlicer, as print3d (MIT) has collected them. All have a 0.4 mm nozzle.
const KNOWN: [Known; 9] = [
    ("a1-0.4", "Bambu Lab A1", [256.0, 256.0, 256.0], THIN, None),
    ("elegoo-cc-0.4", "Elegoo Centauri Carbon", [256.0, 256.0, 256.0], THIN, Some([246.0, 0.0, 256.0, 20.0])),
    ("elegoo-cc2-0.4", "Elegoo Centauri Carbon 2", [256.0, 256.0, 256.0], THIN, Some([246.0, 0.0, 256.0, 20.0])),
    ("p2s-0.4", "Bambu Lab P2S", [256.0, 256.0, 256.0], THIN, None),
    ("prusa-core-one-0.4", "Prusa CORE One and One+", [250.0, 220.0, 270.0], None, None),
    ("prusa-mini-0.4", "Prusa MINI and MINI+", [180.0, 180.0, 180.0], None, None),
    ("prusa-mk4s-0.4", "Prusa MK4S", [250.0, 210.0, 220.0], None, None),
    ("x1c-0.4", "Bambu Lab X1 Carbon", [256.0, 256.0, 250.0], THIN, Some([0.0, 0.0, 18.0, 28.0])),
    ("x2d-0.4", "Bambu Lab X2D", [256.0, 256.0, 261.0], THIN, None),
];

pub fn known() -> Vec<Printer> {
    KNOWN.iter().map(|k| Printer { key: k.0.into(), name: k.1.into(), bed: k.2, nozzle: 0.4, layers: k.3, closed: k.4 }).collect()
}

/// The known printers as JSON.
pub fn list() -> String {
    let one = |p: Printer| format!(r#"{{"key":"{}","name":"{}","bed_mm":[{},{},{}],"nozzle_mm":{}}}"#, p.key, p.name, p.bed[0], p.bed[1], p.bed[2], p.nozzle);
    format!("[{}]", known().into_iter().map(one).collect::<Vec<_>>().join(","))
}

/// A printer by its key, or as JSON: name, bed_mm [x, y, z], nozzle_mm, and layers_mm [thinnest, thickest] if wanted.
pub fn find(s: &str) -> Result<Printer, String> {
    let s = s.trim();
    if !s.starts_with('{') {
        let short = |k: &str| k.trim_end_matches("-0.4").to_string();
        return known().into_iter().find(|p| p.key.eq_ignore_ascii_case(s) || short(&p.key).eq_ignore_ascii_case(s)).ok_or(format!("no printer {s} is known; see `willitprint printers`, or give a JSON file with bed_mm and nozzle_mm"));
    }
    let j = Json::parse(s).ok_or("the printer file is not valid JSON")?;
    let list = |k: &str| j.get(k).list().iter().filter_map(|v| v.num()).map(|v| v as f32).collect::<Vec<_>>();
    let bed: [f32; 3] = list("bed_mm").try_into().ok().filter(|b: &[f32; 3]| b.iter().all(|v| (10.0..=2000.0).contains(v))).ok_or("the printer needs bed_mm: how far it prints along x, y and z, such as [220, 220, 250]")?;
    let nozzle = j.get("nozzle_mm").num().map_or(0.4, |v| v as f32);
    if !(0.05..=3.0).contains(&nozzle) {
        return Err("nozzle_mm is the width of the nozzle's hole, such as 0.4".into());
    }
    let name = j.get("name").str().unwrap_or("the printer").to_string();
    Ok(Printer { key: j.get("key").str().unwrap_or("").into(), name, bed, nozzle, layers: list("layers_mm").try_into().ok(), closed: list("blocked_mm").try_into().ok() })
}

/// How two parts are meant to go together, from tight to loose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Press,
    Snug,
    Slide,
    Free,
}
pub const KINDS: [(&str, Kind); 4] = [("press", Kind::Press), ("snug", Kind::Snug), ("slide", Kind::Slide), ("free", Kind::Free)];

/// Two parts, by name, and their fit.
#[derive(Clone, Debug)]
pub struct Fit {
    pub a: String,
    pub b: String,
    pub kind: Kind,
}
impl Fit {
    /// `Lid,Box=slide`
    pub fn read(s: &str) -> Result<Fit, String> {
        let bad = || format!("{s}: a fit is written as PART,PART=KIND, and KIND is press, snug, slide or free");
        let (pair, kind) = s.rsplit_once('=').ok_or_else(bad)?;
        let (a, b) = pair.split_once(',').ok_or_else(bad)?;
        let kind = KINDS.iter().find(|k| k.0.eq_ignore_ascii_case(kind.trim())).ok_or_else(bad)?.1;
        Ok(Fit { a: a.trim().into(), b: b.trim().into(), kind })
    }
}

/// The gap at each side that a fit needs, in mm: press, snug, slide, free. The usual start for a 0.4 mm nozzle; a printed coupon tells better.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clearance(pub [f32; 4]);
impl Default for Clearance {
    fn default() -> Self {
        Clearance([0.05, 0.10, 0.20, 0.35])
    }
}
impl Clearance {
    pub fn of(&self, k: Kind) -> f32 {
        self.0[k as usize]
    }
    /// From JSON such as {"clearance_mm": {"slide": 0.15}}, the file print3d keeps, or from `slide=0.15,free=0.3`.
    pub fn read(s: &str) -> Result<Clearance, String> {
        let mut o = Clearance::default();
        let mut set = |k: &str, v: Option<f32>| {
            let i = KINDS.iter().position(|q| q.0.eq_ignore_ascii_case(k.trim())).ok_or(format!("no fit {k}; there are press, snug, slide and free"))?;
            o.0[i] = v.filter(|v| (0.0..=1.0).contains(v)).ok_or(format!("the clearance of {k} is in mm for each side, from 0 to 1"))?;
            Ok::<_, String>(())
        };
        if s.trim_start().starts_with('{') {
            let j = Json::parse(s).ok_or("the clearances are not valid JSON")?;
            let j = if let Json::Map(_) = j.get("clearance_mm") { j.get("clearance_mm") } else { &j };
            let Json::Map(m) = j else { return Err("the clearances are not an object".into()) };
            for (k, v) in m {
                set(k, v.num().map(|v| v as f32))?;
            }
        } else {
            for q in s.split(',') {
                let (k, v) = q.split_once('=').ok_or("clearances are written as slide=0.15,free=0.3, or come from a JSON file")?;
                set(k, v.trim().parse().ok())?;
            }
        }
        if o.0.windows(2).any(|w| w[0] > w[1]) {
            return Err(format!("clearances must grow from press to snug, slide and free; these are {:?}", o.0));
        }
        Ok(o)
    }
}

/// A coupon to print: a pin of 10 mm, and eight rings with gaps of 0.05 to 0.40 mm at each side. A ring has a notch for each 0.05 mm.
pub fn coupon() -> Vec<crate::model::Part> {
    use crate::model::{Part, Tri, V};
    const N: usize = 160;
    let ring = |c: [f32; 2], r: &dyn Fn(f32) -> f32, z: f32| -> Vec<V> {
        (0..N).map(|i| { let a = i as f32 / N as f32 * std::f32::consts::TAU; [c[0] + r(a) * a.cos(), c[1] + r(a) * a.sin(), z] }).collect()
    };
    let wall = |a: &[V], b: &[V], t: &mut Vec<Tri>| (0..N).for_each(|i| { let j = (i + 1) % N; t.extend([[a[i], a[j], b[j]], [a[i], b[j], b[i]]]) });
    let mut o = vec![];
    for k in 1..=8usize {
        let c = [((k - 1) % 4) as f32 * 24.0 + 12.0, ((k - 1) / 4) as f32 * 24.0 + 36.0];
        let gap = k as f32 * 0.05;
        let notched = move |a: f32| { let s = a / std::f32::consts::TAU * 16.0; if s < k as f32 && (s.fract() - 0.5).abs() < 0.22 { 8.8 } else { 10.0 } };
        let round = move |_: f32| 5.0 + gap;
        let (o0, o1, i0, i1) = (ring(c, &notched, 0.0), ring(c, &notched, 8.0), ring(c, &round, 0.0), ring(c, &round, 8.0));
        let mut t = vec![];
        wall(&o0, &o1, &mut t);
        wall(&o1, &i1, &mut t);
        wall(&i1, &i0, &mut t);
        wall(&i0, &o0, &mut t);
        o.push(Part { name: format!("Ring {gap:.2}"), tris: t });
    }
    let c = [48.0, 11.0];
    // The foot is wide to hold, and the tip is bevelled so that the pin finds the hole.
    let up: Vec<Vec<V>> = [(9.0, 0.0), (9.0, 5.0), (5.0, 5.0), (5.0, 24.0), (4.2, 25.0)].iter().map(|&(r, z)| ring(c, &move |_| r, z)).collect();
    let mut t = vec![];
    up.windows(2).for_each(|w| wall(&w[0], &w[1], &mut t));
    for i in 0..N {
        let j = (i + 1) % N;
        t.extend([[[c[0], c[1], 0.0], up[0][j], up[0][i]], [[c[0], c[1], 25.0], up[4][i], up[4][j]]]);
    }
    o.push(Part { name: "Pin".into(), tris: t });
    o
}
