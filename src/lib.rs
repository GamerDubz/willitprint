//! Tells whether a 3D print will fail, before it is printed: from the sliced file, or from the model.

pub mod check;
pub mod gcode;
#[cfg(not(target_arch = "wasm32"))]
pub mod http;
pub mod json;
pub mod mcp;
pub mod model;
pub mod png;
pub mod shape;
pub mod view;
#[cfg(target_arch = "wasm32")]
mod web;
pub mod zip;

pub use check::{Finding, Level, Limits, Report, check};
pub use gcode::{Print, read};
use json::quote;
use shape::Advice;

/// A file that has been checked. `advice` is there for models, and not for sliced files.
pub struct Checked {
    pub print: Print,
    pub report: Report,
    pub advice: Option<Advice>,
    pub tris: Vec<model::Tri>,
}

/// Checks a sliced file or a model. `limits` gets the material the file names and says what to allow.
pub fn check_file(data: &[u8], limits: impl FnOnce(&mut Print) -> Result<Limits, String>) -> Result<Checked, String> {
    if model::is_model(data) {
        let lim = limits(&mut Print::default())?;
        let tris = model::load(data)?;
        let (print, report, advice) = shape::check(&tris, &lim)?;
        return Ok(Checked { print, report, advice: Some(advice), tris });
    }
    let mut print = read(data)?;
    let lim = limits(&mut print)?;
    let report = check(&print, &lim);
    Ok(Checked { print, report, advice: None, tris: vec![] })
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
        }
        o
    }

    pub fn to_text(&self, name: &str) -> String {
        let Some(a) = &self.advice else { return to_text(name, &self.print, &self.report) };
        let s = self.report.size;
        let mut o = findings(name, &self.report);
        o += &format!("  model of {:.0} x {:.0} x {:.0} mm, {:.1} cm3, checked as it lies and without supports", s[3] - s[0], s[4] - s[1], s[5], self.report.volume / 1000.0);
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
                r#"{{"code":"{}","level":"{level}","layer":{},"z":{:.2},"x":{:.1},"y":{:.1},"value":{:.2},"unit":"{}","count":{},"text":{},"fix":{}}}"#,
                f.code, f.layer, f.z, f.at[0], f.at[1], f.value, f.unit, f.count, quote(&f.text), quote(f.fix)
            )
        })
        .collect();
    format!(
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
    )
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
        o += &format!("  {mark}  layer {} (z {:.1}) at x {:.0} y {:.0}: {}{more}\n        {}\n", f.layer, f.z, f.at[0], f.at[1], f.text, f.fix);
    }
    o
}
