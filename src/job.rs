//! What may be asked on top of a plain check: a printer, parts one by one, fits, and whether a sliced file is this model.

use crate::check::{Finding, Level, Limits, Report};
use crate::gcode::Print;
use crate::model::{self, Part, Tri, bounds};
use crate::near::{Body, Skin, pair, skin};
use crate::json::Json;
use crate::printer::{self, Clearance, Fit, KINDS, Printer};
use crate::shape::{self, Advice, Turn};
use crate::{Checked, check, read};

#[derive(Default)]
pub struct Job<'a> {
    pub printer: Option<Printer>,
    /// Check each part alone, as it lies on the plate by itself.
    pub each: bool,
    pub fits: Vec<Fit>,
    pub clearance: Clearance,
    /// For a sliced file: the model it should be.
    pub against: Option<&'a [u8]>,
}

impl Job<'_> {
    /// From JSON: printer (a key, or an object such as a printer file holds), each, fits (a list of "A,B=slide") and clearance_mm.
    pub fn read(j: &Json) -> Result<Self, String> {
        let mut o = Job { each: *j.get("each") == Json::Bool(true), ..Default::default() };
        match j.get("printer") {
            Json::Null => {}
            Json::Str(s) if s.is_empty() => {}
            Json::Str(s) => o.printer = Some(printer::find(s)?),
            v => o.printer = Some(printer::find(&v.to_string())?),
        }
        for f in j.get("fits").list() {
            o.fits.push(Fit::read(f.str().ok_or("fits is a list of texts such as \"Lid,Box=slide\"")?)?);
        }
        if let v @ Json::Map(_) = j.get("clearance_mm") {
            o.clearance = Clearance::read(&v.to_string())?;
        }
        Ok(o)
    }
}

/// A part of the model and how it did.
#[derive(Clone, Debug)]
pub struct Note {
    pub name: String,
    /// Alike parts that it stands for.
    pub count: usize,
    pub size: [f32; 3],
    /// mm3
    pub volume: f32,
    pub verdict: &'static str,
    pub findings: usize,
    /// Only when it was checked alone.
    pub best: Option<Turn>,
    pub skin: Skin,
    /// Where its triangles are in the list of the model.
    pub tris: std::ops::Range<usize>,
}

/// Two parts and the gap between them.
#[derive(Clone, Debug)]
pub struct Measured {
    pub a: String,
    pub b: String,
    pub kind: &'static str,
    pub gap: Option<f32>,
    pub overlap: f32,
    pub wanted: f32,
    pub verdict: &'static str,
}

fn finding(code: &'static str, level: Level, at: [f32; 3], value: f32, unit: &'static str, text: String, fix: &'static str) -> Finding {
    Finding { code, level, layer: (at[2] / 0.2) as usize + 1, z: at[2], at: [at[0], at[1]], value, unit, text, fix, count: 1, part: None }
}

fn volume(t: &[Tri]) -> f32 {
    let o = t.first().map_or([0.0; 3], |t| t[0]);
    (t.iter().map(|t| model::dot(model::sub(t[0], o), model::cross(model::sub(t[1], o), model::sub(t[2], o))) as f64).sum::<f64>() / 6.0).abs() as f32
}

fn verdict<'a>(f: impl Iterator<Item = &'a Finding>) -> &'static str {
    match f.map(|f| f.level).max() {
        None => "ok",
        Some(Level::Warning) => "risky",
        Some(Level::Failure) => "fail",
    }
}

/// What a person calls a part.
fn called(p: &Part, i: usize) -> String {
    if p.name.is_empty() { format!("part {}", i + 1) } else { p.name.clone() }
}

pub fn run(data: &[u8], limits: impl FnOnce(&mut Print) -> Result<Limits, String>, job: &Job) -> Result<Checked, String> {
    if !model::is_model(data) {
        if job.each || !job.fits.is_empty() {
            return Err("this file is sliced already: parts and fits are looked at in the model".into());
        }
        let mut print = read(data)?;
        let lim = limits(&mut print)?;
        // Many files do not name their plate; the printer does.
        let own = (print.bed, print.nozzle);
        if let Some(p) = &job.printer {
            print.bed = print.bed.or(Some([0.0, 0.0, p.bed[0], p.bed[1]]));
            print.nozzle = print.nozzle.or(Some(p.nozzle));
        }
        let mut report = check(&print, &lim);
        if let Some(p) = &job.printer {
            sliced_for(p, own, &print, &mut report);
        }
        if let Some(m) = job.against {
            same_as(&model::load_parts(m).map_err(|e| format!("the model to compare with: {e}"))?, &print, &lim, &mut report)?;
        }
        sort(&mut report.findings);
        return Ok(Checked { print, report, advice: None, tris: vec![], parts: vec![], fits: vec![], each: false });
    }
    if job.against.is_some() {
        return Err("only a sliced file can be compared with a model".into());
    }
    let lim = limits(&mut Print::default())?;
    let parts = model::load_parts(data)?;
    let mut fits = vec![];
    let more = measure(&parts, job, &mut fits)?;
    if job.each && parts.len() > 1 {
        let (mut c, moved) = one_by_one(&parts, &lim, job.printer.as_ref())?;
        c.fits = fits;
        // Found where the parts go together; shown where the part lies now.
        c.report.findings.extend(more.into_iter().map(|(i, mut f)| {
            f.at = [f.at[0] + moved[i][0], f.at[1] + moved[i][1]];
            f.z += moved[i][2];
            f.layer = (f.z.max(0.0) / 0.2) as usize + 1;
            f
        }));
        sort(&mut c.report.findings);
        return Ok(c);
    }
    let tris: Vec<Tri> = parts.iter().flat_map(|p| p.tris.iter().copied()).collect();
    let (print, mut report, advice) = shape::check(&tris, &lim)?;
    if let Some(p) = &job.printer {
        report.findings.extend(too_big(&tris, p, parts.len() > 1));
    }
    let skins: Vec<Skin> = parts.iter().map(|p| skin(&p.tris)).collect();
    report.findings.extend(skins.iter().zip(&parts).filter_map(|(s, _)| inside_out(s)));
    if parts.len() > 1 {
        name_parts(&parts, &mut report.findings);
    }
    let one = parts.len() == 1;
    let notes = parts
        .iter()
        .zip(skins)
        .enumerate()
        .map(|(i, (p, skin))| {
            let from = parts[..i].iter().map(|p| p.tris.len()).sum();
            let name = called(p, i);
            let mine = || report.findings.iter().filter(|f| one || f.part.as_deref() == Some(&*name));
            let [a, b] = bounds(&p.tris);
            Note { count: 1, size: model::sub(b, a), volume: volume(&p.tris), verdict: verdict(mine()), findings: mine().count(), best: None, name: name.clone(), skin, tris: from..from + p.tris.len() }
        })
        .collect();
    report.findings.extend(more.into_iter().map(|m| m.1));
    sort(&mut report.findings);
    Ok(Checked { print, report, advice: Some(advice), tris, parts: notes, fits, each: false })
}

fn sort(f: &mut [Finding]) {
    f.sort_by(|a, b| b.level.cmp(&a.level).then(a.z.total_cmp(&b.z)));
}

fn inside_out(s: &Skin) -> Option<Finding> {
    let at = s.turned?;
    Some(finding("inside-out", Level::Warning, at, 1.0, "pieces", "a piece has its surface inside out: the slicer may leave it out".into(), "turn the faces of that piece around in your CAD program, or repair the model in the slicer"))
}

/// Says of each finding which part it is on: the one with a surface closest to it.
fn name_parts(parts: &[Part], found: &mut [Finding]) {
    let mut bodies: Vec<Option<Body>> = parts.iter().map(|_| None).collect();
    let boxes: Vec<_> = parts.iter().map(|p| bounds(&p.tris)).collect();
    for f in found {
        // The middle of the layer, where the plastic is.
        let v = [f.at[0], f.at[1], (f.z - if matches!(f.code, "thin-wall" | "narrow-gap" | "open-mesh") { 0.0 } else { 0.1 }).max(0.0)];
        let off = |b: &[model::V; 2]| (0..3).map(|k| (b[0][k] - v[k]).max(v[k] - b[1][k]).max(0.0).powi(2)).sum::<f32>().sqrt();
        let mut near: Vec<(f32, usize)> = boxes.iter().enumerate().map(|(i, b)| (off(b), i)).collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut best = (f32::MAX, near[0].1);
        for (d, i) in near {
            if d >= best.0 {
                break;
            }
            let here = bodies[i].get_or_insert_with(|| Body::new(&parts[i])).near(v, best.0.min(1e6));
            if here < best.0 {
                best = (here, i);
            }
        }
        f.part = Some(called(&parts[best.1], best.1));
    }
}

/// Does it fit the plate, whichever way it is turned on it?
fn too_big(tris: &[Tri], p: &Printer, several: bool) -> Option<Finding> {
    let [a, b] = bounds(tris);
    let s = model::sub(b, a);
    let fits = |w: f32, d: f32| w <= p.bed[0] && d <= p.bed[1];
    let flat = fits(s[0], s[1]) || fits(s[1], s[0]) || (1..90).any(|t| {
        let (sin, cos) = (t as f32).to_radians().sin_cos();
        let r = tris.iter().flatten().fold([f32::MAX, f32::MIN, f32::MAX, f32::MIN], |r, v| {
            let (x, y) = (v[0] * cos - v[1] * sin, v[0] * sin + v[1] * cos);
            [r[0].min(x), r[1].max(x), r[2].min(y), r[3].max(y)]
        });
        fits(r[1] - r[0], r[3] - r[2])
    });
    if flat && s[2] <= p.bed[2] {
        return None;
    }
    let over = if flat { s[2] - p.bed[2] } else { (s[0] - p.bed[0]).max(s[1] - p.bed[1]).max(0.1) };
    let fix = if several { "check the parts one by one with --each, and print them on several plates" } else { "scale it down, lay it down if it is too tall, or cut it into pieces" };
    Some(finding("too-big", Level::Failure, [a[0], a[1], 0.0], over, "mm", format!("{:.0} x {:.0} x {:.0} mm does not fit the {}, which prints {:.0} x {:.0} x {:.0} mm", s[0], s[1], s[2], p.name, p.bed[0], p.bed[1], p.bed[2]), fix))
}

/// Are these two the same shape, only in another place?
fn alike(a: &Part, b: &Part) -> bool {
    let (p, q) = (bounds(&a.tris)[0], bounds(&b.tris)[0]);
    a.tris.len() == b.tris.len() && a.tris.iter().flatten().zip(b.tris.iter().flatten()).all(|(v, w)| (0..3).all(|k| (v[k] - p[k] - w[k] + q[k]).abs() < 0.01))
}

/// Checks every part as if it were alone on the plate, and lays them all out side by side for the picture.
fn one_by_one(parts: &[Part], lim: &Limits, printer: Option<&Printer>) -> Result<(Checked, Vec<model::V>), String> {
    let mut kinds: Vec<(usize, usize)> = vec![];
    let mut like = vec![0; parts.len()];
    for i in 0..parts.len() {
        like[i] = i;
        match kinds.iter_mut().find(|k| alike(&parts[k.0], &parts[i])) {
            Some(k) => {
                k.1 += 1;
                like[i] = k.0;
            }
            None => kinds.push((i, 1)),
        }
    }
    let mut corner = vec![[0f32; 3]; parts.len()];
    let wide = printer.map_or(256.0, |p| p.bed[0]);
    let (mut at, mut row) = ([0f32; 2], 0f32);
    let (mut all, mut found, mut notes, mut support): (Vec<Tri>, Vec<Finding>, Vec<Note>, f32) = (vec![], vec![], vec![], 0.0);
    for (i, count) in kinds {
        let [low, high] = bounds(&parts[i].tris);
        let s = model::sub(high, low);
        if at[0] > 0.0 && at[0] + s[0] > wide {
            at = [0.0, at[1] + row + 10.0];
            row = 0.0;
        }
        let tris: Vec<Tri> = parts[i].tris.iter().map(|t| t.map(|v| [v[0] - low[0] + at[0], v[1] - low[1] + at[1], v[2] - low[2]])).collect();
        corner[i] = [at[0], at[1], 0.0];
        let name = called(&parts[i], i);
        let mut mine;
        let mut best = None;
        match shape::check(&tris, lim) {
            Ok((_, r, a)) => {
                mine = r.findings;
                best = a.best;
                support += a.support * count as f32;
            }
            Err(e) => mine = vec![finding("open-mesh", Level::Failure, [at[0], at[1], 0.0], 0.0, "edges", e, "repair the model in your slicer or CAD program, then check again")],
        }
        let skin = skin(&tris);
        mine.extend(inside_out(&skin));
        mine.extend(printer.and_then(|p| too_big(&tris, p, false)));
        mine.iter_mut().for_each(|f| f.part = Some(name.clone()));
        notes.push(Note { name, count, size: s, volume: volume(&tris), verdict: verdict(mine.iter()), findings: mine.len(), best, skin, tris: all.len()..all.len() + tris.len() });
        found.extend(mine);
        all.extend(tris);
        at[0] += s[0] + 10.0;
        row = row.max(s[1]);
    }
    let print = shape::slice(&all);
    let [a, b] = bounds(&all);
    let volume = print.layers.iter().map(|l| l.volume).sum();
    let report = Report { findings: found, size: [a[0], a[1], 0.0, b[0], b[1], b[2]], volume, bodies: notes.len() };
    let moved = (0..parts.len()).map(|i| model::sub(corner[like[i]], bounds(&parts[i].tris)[0])).collect();
    Ok((Checked { print, report, advice: Some(Advice { support, best: None }), tris: all, parts: notes, fits: vec![], each: true }, moved))
}

/// Measures the named fits, and looks for other parts that run into each other.
fn measure(parts: &[Part], job: &Job, out: &mut Vec<Measured>) -> Result<Vec<(usize, Finding)>, String> {
    let mut found = vec![];
    if job.fits.is_empty() {
        return Ok(found);
    }
    let names: Vec<String> = parts.iter().enumerate().map(|(i, p)| called(p, i)).collect();
    let find = |n: &str| {
        let l: Vec<usize> = (0..names.len()).filter(|&i| names[i].eq_ignore_ascii_case(n)).collect();
        let mut all = names.clone();
        all.dedup();
        all.truncate(20);
        if l.is_empty() { Err(format!("no part {n} for the fit; there are {}", all.join(", "))) } else { Ok(l) }
    };
    let bodies: Vec<Body> = parts.iter().map(Body::new).collect();
    let mut asked = vec![];
    for f in &job.fits {
        let (a, b) = (find(&f.a)?, find(&f.b)?);
        let wanted = job.clearance.of(f.kind);
        let kind = KINDS[f.kind as usize].0;
        let mut any = false;
        for (&i, &j) in a.iter().flat_map(|i| b.iter().map(move |j| (i, j))).filter(|(i, j)| i != j) {
            asked.push((i.min(j), i.max(j)));
            let m = pair(&bodies[i], &bodies[j]);
            // Of several alike parts only those that meet are a pair.
            if m.gap.is_none() && !m.touch && m.overlap == 0.0 {
                continue;
            }
            any = true;
            let who = format!("{} and {}", names[i], names[j]);
            let gap = m.gap.or(m.touch.then_some(0.0));
            let verdict = match gap {
                _ if m.overlap > 0.02 => "overlap",
                Some(g) if g < wanted - 0.04 => "tight",
                Some(g) if g > wanted + 0.10 => "loose",
                _ => "ok",
            };
            let g = gap.unwrap_or(0.0);
            let mut note = |code, level, value, text, fix| found.push((i, Finding { part: Some(names[i].clone()), ..finding(code, level, m.at, value, "mm", text, fix) }));
            match verdict {
                "overlap" => note("overlap", Level::Failure, m.overlap, format!("{who} run {:.2} mm into each other: they will not go together", m.overlap), "cut one of them back until the gap at each side is what the fit needs"),
                "tight" => note("tight-fit", Level::Warning, g, format!("{who} have {g:.2} mm at each side, and a {kind} fit needs {wanted:.2} mm"), "make the hole larger or the other part smaller"),
                "loose" => note("loose-fit", Level::Warning, g, format!("{who} have {g:.2} mm at each side, and a {kind} fit needs only {wanted:.2} mm"), "make the hole smaller or the other part larger"),
                _ => {}
            }
            out.push(Measured { a: names[i].clone(), b: names[j].clone(), kind, gap, overlap: m.overlap, wanted, verdict });
        }
        if !any {
            found.push((a[0], finding("no-fit", Level::Warning, [0.0; 3], 0.0, "mm", format!("{} and {} are not within 1 mm of each other, so their fit cannot be measured", f.a, f.b), "save the model with its parts where they go when put together")));
            out.push(Measured { a: f.a.clone(), b: f.b.clone(), kind, gap: None, overlap: 0.0, wanted, verdict: "unmeasured" });
        }
    }
    for i in 0..parts.len() {
        for j in i + 1..parts.len() {
            if asked.contains(&(i, j)) {
                continue;
            }
            let m = pair(&bodies[i], &bodies[j]);
            if m.overlap > 0.1 {
                let text = format!("{} and {} run {:.2} mm into each other", names[i], names[j], m.overlap);
                found.push((i, Finding { part: Some(names[i].clone()), ..finding("overlap", Level::Warning, m.at, m.overlap, "mm", text, "cut one of them back, unless they are meant to be one piece") }));
            }
        }
    }
    Ok(found)
}

/// Is the file made for this printer?
fn sliced_for(p: &Printer, (bed, nozzle): (Option<[f32; 4]>, Option<f32>), print: &Print, r: &mut Report) {
    let s = r.size;
    let mut add = |code, level, at, value, text, fix| r.findings.push(finding(code, level, at, value, "mm", text, fix));
    let corner = [s[0], s[1], 0.0];
    if let Some(d) = nozzle.filter(|d| (d - p.nozzle).abs() > 0.01) {
        add("wrong-printer", Level::Failure, corner, d, format!("the file is sliced for a {d} mm nozzle, and the {} has {} mm", p.name, p.nozzle), "choose the right printer in the slicer and slice again");
    }
    if let Some(b) = bed {
        let (w, d) = (b[2] - b[0], b[3] - b[1]);
        if (w - p.bed[0]).abs() > 5.0 || (d - p.bed[1]).abs() > 5.0 {
            add("wrong-printer", Level::Failure, corner, w, format!("the file is sliced for a plate of {w:.0} x {d:.0} mm, and the {} has {:.0} x {:.0} mm", p.name, p.bed[0], p.bed[1]), "choose the right printer in the slicer and slice again");
        }
    }
    if s[5] > p.bed[2] + 0.05 {
        add("too-tall", Level::Failure, [s[0], s[1], s[5]], s[5] - p.bed[2], format!("the print is {:.1} mm tall, and the {} reaches {:.0} mm", s[5], p.name, p.bed[2]), "lay the model down, scale it down or cut it");
    }
    if let Some(c) = p.closed {
        let hit = print.layers.iter().find_map(|l| print.lines[l.from..l.to].iter().find(|k| (0..2).all(|i| k.a[i].min(k.b[i]) < c[i + 2] && k.a[i].max(k.b[i]) > c[i])).map(|k| (l.z, k.a)));
        if let Some((z, a)) = hit {
            add("blocked-corner", Level::Failure, [a[0], a[1], z], 0.0, format!("the print uses a corner of the plate that the {} needs for itself (x {:.0} to {:.0}, y {:.0} to {:.0})", p.name, c[0], c[2], c[1], c[3]), "move the model away from that corner");
        }
    }
    if let Some([low, high]) = p.layers {
        let odd = print.layers.iter().skip(1).find(|l| l.height > high + 0.011 || l.height < low - 0.011);
        if let Some(l) = odd {
            add("layer-height", Level::Warning, [s[0], s[1], l.z], l.height, format!("layers of {:.2} mm: the {} is made for {low} to {high} mm with this nozzle", l.height, p.name), "choose a layer height in that range");
        }
    }
}

/// How wide it is at its narrowest and its widest, seen from every side: the same however it is turned on the plate.
fn widths(p: &[([f32; 2], f32)]) -> [f32; 2] {
    (0..60).fold([f32::MAX, 0.0], |w, i| {
        let (sin, cos) = (i as f32 * 3.0).to_radians().sin_cos();
        let [a, b] = p.iter().fold([f32::MAX, f32::MIN], |r, (v, half)| {
            let at = v[0] * cos + v[1] * sin;
            [r[0].min(at - half), r[1].max(at + half)]
        });
        [w[0].min(b - a), w[1].max(b - a)]
    })
}

/// How many separate things the layer at that height shows.
fn islands(p: &Print, z: f32) -> usize {
    const CELL: f32 = 0.5;
    let Some(l) = p.layers.iter().find(|l| l.z >= z) else { return 0 };
    let mut open = std::collections::HashMap::new();
    for k in p.lines[l.from..l.to].iter().filter(|k| !k.support) {
        let d = [k.b[0] - k.a[0], k.b[1] - k.a[1]];
        let n = (d[0].hypot(d[1]) / (CELL * 0.5)).ceil().max(1.0);
        for i in 0..=n as usize {
            let c = [0, 1].map(|q| ((k.a[q] + d[q] * i as f32 / n) / CELL).floor() as i32);
            *open.entry(c).or_insert(0) += 1;
        }
    }
    let mut count = 0;
    while let Some(&c) = open.keys().next() {
        let (mut todo, mut size) = (vec![c], 0);
        while let Some(c) = todo.pop() {
            if open.remove(&c).is_some() {
                size += 1;
                todo.extend((0..9).map(|i| [c[0] + i % 3 - 1, c[1] + i / 3 - 1]));
            }
        }
        // Less is a drip.
        count += (size > 8) as usize;
    }
    count
}

/// Is the sliced file this model? Height, width and the number of things on the plate must agree.
fn same_as(parts: &[Part], print: &Print, lim: &Limits, r: &mut Report) -> Result<(), String> {
    let tris: Vec<Tri> = parts.iter().flat_map(|p| p.tris.iter().copied()).collect();
    let solid = check(&shape::slice(&tris), lim);
    let (bodies, tall) = (solid.bodies, solid.size[5]);
    let part = || print.layers.iter().filter(|l| print.lines[l.from..l.to].iter().any(|k| !k.support));
    let top = part().fold(0f32, |a, l| a.max(l.z));
    let high = part().map(|l| l.height).fold(0.2f32, f32::max);
    let mut add = |code, level, value, text, fix| r.findings.push(finding(code, level, [r.size[0], r.size[1], top], value, "mm", text, fix));
    if (top - tall).abs() > high * 1.5 + 0.1 {
        add("not-the-model", Level::Failure, top - tall, format!("the print is {top:.1} mm tall and the model {tall:.1} mm: it was scaled, turned, cut, or is another model"), "slice this model again; if it was turned or stands on a raft on purpose, compare it with the turned model");
        return Ok(());
    }
    // Above the first layers, where skirts and brims are.
    let from = (tall * 0.3).min(2.0);
    if bodies == 1 {
        let mut p = vec![];
        for k in part().filter(|l| l.z > from + 0.01).flat_map(|l| &print.lines[l.from..l.to]).filter(|k| !k.support) {
            p.extend([(k.a, k.width / 2.0), (k.b, k.width / 2.0)]);
        }
        let mut m = vec![];
        for t in tris.iter().filter(|t| t.iter().any(|v| v[2] > from)) {
            for i in 0..3 {
                let (p, q) = (t[i], t[(i + 1) % 3]);
                // Where the edge comes up through that height, and its ends above it.
                if p[2] >= from {
                    m.push(([p[0], p[1]], 0.0));
                }
                if (p[2] >= from) != (q[2] >= from) {
                    let f = (from - p[2]) / (q[2] - p[2]);
                    m.push(([p[0] + (q[0] - p[0]) * f, p[1] + (q[1] - p[1]) * f], 0.0));
                }
            }
        }
        let (a, b) = (widths(&p), widths(&m));
        let by = (a[0] - b[0]).abs().max((a[1] - b[1]).abs());
        if by > 1.0 + b[1] * 0.01 {
            add("not-the-model", Level::Failure, by, format!("the print is {:.1} mm across at its widest and {:.1} mm at its narrowest, and the model {:.1} and {:.1} mm: it was scaled, or is another model", a[1], a[0], b[1], b[0]), "slice this model again at its own size");
        }
        return Ok(());
    }
    let (n, m) = (islands(print, from), islands(&shape::slice(&tris), from));
    if n != m {
        add("missing-part", Level::Warning, n as f32, format!("{n} separate things stand on the plate {from:.1} mm up, and in the model {m}: a part may be missing, or there twice"), "check in the slicer that every part is on the plate once");
    }
    Ok(())
}
