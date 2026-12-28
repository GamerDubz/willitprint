//! Tells whether a 3D print will fail, before it is printed: from the sliced file, or from the model.

pub mod bgcode;
pub mod check;
pub mod gcode;
#[cfg(not(target_arch = "wasm32"))]
pub mod http;
pub mod job;
pub mod json;
pub mod mcp;
pub mod model;
pub mod near;
pub mod png;
pub mod printer;
pub mod shape;
pub mod view;
#[cfg(target_arch = "wasm32")]
mod web;
pub mod zip;

pub use check::{Finding, Level, Limits, Report, check};
pub use gcode::{Print, read};
pub use job::Job;
pub use printer::{Clearance, Fit, Printer};
use json::quote;
use shape::Advice;

/// A file that has been checked. `advice` is there for models, and not for sliced files.
pub struct Checked {
    pub print: Print,
    pub report: Report,
    pub advice: Option<Advice>,
    pub tris: Vec<model::Tri>,
    /// The parts of a model.
    pub parts: Vec<job::Note>,
    pub fits: Vec<job::Measured>,
    /// The parts were checked one by one, and lie side by side in `tris`.
    pub each: bool,
}

/// Checks a sliced file or a model. `limits` gets the material the file names and says what to allow.
pub fn check_file(data: &[u8], limits: impl FnOnce(&mut Print) -> Result<Limits, String>) -> Result<Checked, String> {
    job::run(data, limits, &job::Job::default())
}

impl Checked {
    pub fn to_json(&self) -> String {
        let mut o = to_json(&self.print, &self.report);
        if let Some(a) = &self.advice {
            let cm3 = |v: f32| v / 1000.0;
            let best = a.best.as_ref().map_or("null".into(), |t| {
                format!(r#"{{"turn_x":{},"turn_y":{},"verdict":"{}","support_cm3":{:.2}}}"#, t.x, t.y, t.verdict, cm3(t.support))
            });
            o.pop();
            o += &format!(r#","kind":"model","support_cm3":{:.2},"best_way_up":{best}}}"#, cm3(a.support));
            if !self.parts.is_empty() {
                o.pop();
                let list: Vec<_> = self.parts.iter().map(|p| {
                    let best = p.best.as_ref().map(|t| format!(r#","best_way_up":{{"turn_x":{},"turn_y":{},"verdict":"{}"}}"#, t.x, t.y, t.verdict)).unwrap_or_default();
                    format!(r#"{{"name":{},"count":{},"size":[{:.1},{:.1},{:.1}],"volume_cm3":{:.2},"triangles":{},"pieces":{},"through_holes":{},"open_edges":{},"shared_edges":{},"area_cm2":{:.2},"verdict":"{}","findings":{}{best}}}"#, quote(&p.name), p.count, p.size[0], p.size[1], p.size[2], cm3(p.volume), p.skin.triangles, p.skin.pieces, p.skin.holes.map_or("null".into(), |h| h.to_string()), p.skin.open, p.skin.shared, p.skin.area / 100.0, p.verdict, p.findings)
                }).collect();
                o += &format!(r#","model_parts":[{}]}}"#, list.join(","));
            }
            if !self.fits.is_empty() {
                o.pop();
                let list: Vec<_> = self.fits.iter().map(|f| format!(r#"{{"a":{},"b":{},"kind":"{}","gap_mm":{},"overlap_mm":{:.2},"wanted_mm":{:.2},"verdict":"{}"}}"#, quote(&f.a), quote(&f.b), f.kind, f.gap.map_or("null".into(), |g| format!("{g:.2}")), f.overlap, f.wanted, f.verdict)).collect();
                o += &format!(r#","fits":[{}]}}"#, list.join(","));
            }
        }
        o
    }

    pub fn to_text(&self, name: &str) -> String {
        let Some(a) = &self.advice else { return to_text(name, &self.print, &self.report) };
        let s = self.report.size;
        let mut o = findings(name, &self.report);
        o += &format!("  model of {:.0} x {:.0} x {:.0} mm, {:.1} cm3, {}", s[3] - s[0], s[4] - s[1], s[5], self.report.volume / 1000.0, if self.each { "each part checked alone, as it lies and without supports" } else { "checked as it lies and without supports" });
        o += &if a.support > 1.0 { format!("; supports would fill {:.1} cm3\n", a.support / 1000.0) } else { "\n".into() };
        if let Some(t) = &a.best {
            let then = match t.verdict {
                "ok" => "nothing found that would make it fail",
                "risky" => "only warnings are left",
                _ => "something can still fail, but it needs less support",
            };
            let turn: Vec<_> = [("X", t.x), ("Y", t.y)].iter().filter(|x| x.1 != 0.0).map(|(k, v)| format!("{v} degrees around {k}")).collect();
            o += &format!("  better: turn it {}: {then} ({:.1} cm3 of support). --turned OUT.stl saves it that way\n", turn.join(", then "), t.support / 1000.0);
        }
        for p in self.parts.iter().filter(|_| self.parts.len() > 1) {
            let turn = p.best.as_ref().map(|t| format!("; better turned {} degrees around X, then {} around Y", t.x, t.y)).unwrap_or_default();
            o += &format!("  {:5} {}{}: {:.0} x {:.0} x {:.0} mm, {:.1} cm3{turn}\n", p.verdict, p.name, if p.count > 1 { format!(" ({} alike)", p.count) } else { String::new() }, p.size[0], p.size[1], p.size[2], p.volume / 1000.0);
        }
        for f in &self.fits {
            let gap = f.gap.map_or("not measured".into(), |g| format!("{g:.2} mm at each side"));
            o += &format!("  {:5} {} and {}, {} fit: {gap}, wants {:.2} mm\n", f.verdict, f.a, f.b, f.kind, f.wanted);
        }
        o
    }

    /// For parts checked one by one: a file name and an STL file for each kind, the best way up, and how often it is needed.
    pub fn turned_parts(&self) -> Vec<(String, usize, Vec<u8>)> {
        let mut o: Vec<(String, usize, Vec<u8>)> = vec![];
        for p in self.parts.iter().filter(|_| self.each) {
            let t = &self.tris[p.tris.clone()];
            let tris = p.best.as_ref().map_or_else(|| t.to_vec(), |b| shape::turned(t, b.x, b.y));
            let low = model::bounds(&tris)[0];
            let flat: Vec<model::Tri> = tris.iter().map(|t| t.map(|v| model::sub(v, low))).collect();
            // The name comes from the model file: only letters that are safe in the name of a file.
            let name: String = p.name.chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_') { c } else { '_' }).take(60).collect();
            let mut free = name.clone();
            let mut n = 2;
            while o.iter().any(|x| x.0.eq_ignore_ascii_case(&format!("{free}.stl"))) {
                free = format!("{name}-{n}");
                n += 1;
            }
            o.push((format!("{free}.stl"), p.count, model::to_stl(&flat)));
        }
        o
    }

    /// The model in its best way up, as an STL file.
    pub fn turned(&self) -> Option<Vec<u8>> {
        let a = self.advice.as_ref()?;
        Some(model::to_stl(&a.best.as_ref().map_or_else(|| self.tris.clone(), |t| shape::turned(&self.tris, t.x, t.y))))
    }
}

/// The report as JSON.
pub fn to_json(p: &Print, r: &Report) -> String {
    let s = r.size;
    let list: Vec<_> = r
        .findings
        .iter()
        .map(|f| {
            let level = if f.level == Level::Failure { "failure" } else { "warning" };
            format!(
                r#"{{"code":"{}","level":"{level}","layer":{},"z":{:.2},"x":{:.1},"y":{:.1},"value":{:.2},"unit":"{}","count":{},"text":{},"fix":{}{}}}"#,
                f.code, f.layer, f.z, f.at[0], f.at[1], f.value, f.unit, f.count, quote(&f.text), quote(f.fix),
                f.part.as_ref().map(|p| format!(",\"part\":{}", quote(p))).unwrap_or_default()
            )
        })
        .collect();
    let mut o = format!(
        r#"{{"verdict":"{}","findings":[{}],"layers":{},"size":[{:.1},{:.1},{:.1}],"corner":[{:.2},{:.2}],"volume_cm3":{:.2},"seconds":{:.0},"parts":{},"material":{},"slicer":{}}}"#,
        r.verdict(),
        list.join(","),
        p.layers.len(),
        s[3] - s[0],
        s[4] - s[1],
        s[5],
        s[0],
        s[1],
        r.volume / 1000.0,
        p.seconds,
        r.bodies,
        quote(&p.material),
        quote(&p.slicer)
    );
    // What a sliced file sets.
    o.pop();
    if p.heat[1] > 0.0 {
        o += &format!(r#","nozzle_c":[{:.0},{:.0}]"#, p.heat[0], p.heat[1]);
    }
    if p.flow.0 > 0.0 {
        o += &format!(r#","peak_flow_mm3_s":{:.1}"#, p.flow.0);
    }
    if let Some(f) = p.fan {
        o += &format!(r#","fan_percent":{:.0}"#, f * 100.0);
    }
    if !p.macros.is_empty() {
        o += &format!(
            r#","macros_not_read":[{}]"#,
            p.macros
                .iter()
                .map(|m| quote(m))
                .collect::<Vec<_>>()
                .join(",")
        );
    }
    o + "}"
}

/// The report as text.
pub fn to_text(name: &str, p: &Print, r: &Report) -> String {
    let s = r.size;
    let (h, m) = (p.seconds as u32 / 3600, p.seconds as u32 / 60 % 60);
    findings(name, r) + &format!("  {} layers, {:.0} x {:.0} x {:.0} mm, {:.1} cm3, about {h}h {m:02}m\n", p.layers.len(), s[3] - s[0], s[4] - s[1], s[5], r.volume / 1000.0)
}

fn findings(name: &str, r: &Report) -> String {
    let word = match r.verdict() {
        "ok" => "OK: nothing found that would make it fail",
        "risky" => "RISKY",
        _ => "WILL FAIL",
    };
    let mut o = format!("{name}: {word}\n");
    for f in &r.findings {
        let more = if f.count > 1 && f.code != "too-quick" { format!(" ({} places)", f.count) } else { String::new() };
        let mark = if f.level == Level::Failure { "FAIL" } else { "warn" };
        o += &format!("  {mark}  layer {} (z {:.1}) at x {:.0} y {:.0}{}: {}{more}\n        {}\n", f.layer, f.z, f.at[0], f.at[1], f.part.as_ref().map(|p| format!(" on {p}")).unwrap_or_default(), f.text, f.fix);
    }
    o
}
