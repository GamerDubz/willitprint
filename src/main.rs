//! The command line, the MCP server and the web server.

use std::io::Read;
use std::process::ExitCode;
use willitprint::http::Reply;
use willitprint::json::Json;
use willitprint::mcp::{self, Content};
use willitprint::{Checked, Clearance, Fit, Job, Limits, Print, Report, http, job, printer, view};

const HELP: &str = "willitprint: tells whether a 3D print will fail, before you print it

  willitprint FILE...            check .gcode, .bgcode or sliced .3mf files, or models before slicing
                                 (.stl, .3mf, .obj, .glb); - reads standard input
      --json                     one line of JSON for each file
      --png OUT.png              a picture with the problems ringed (red: failure, orange: warning)
      --html OUT.html            one web page with a 3D view, to open or send
      --turned OUT.stl           for a model: save it turned the best way up
                                 with --each, a folder: --turned OUT/ saves every part so
      --material PLA             when the file does not say
      --set NAME=WARN[,FAIL]     change a limit; see `willitprint spec`
      --strict                   warnings count as failures
      --printer a1               also check against a printer: plate, height, nozzle, layers; one of
                                 `willitprint printers`, or a JSON file
      --each                     check the parts of a model one by one, each alone on the plate
      --fit LID,BOX=slide        measure the gap between two parts: press, snug, slide or free
      --clearance slide=0.15     the gaps your printer needs, in mm at each side, or a JSON file
      --model MODEL              for a sliced file: is it this model, whole and at its own size?
  willitprint printers           the printers it knows
  willitprint coupon OUT.stl     a pin and eight rings to print, to find your own clearances
  willitprint mcp [--local]      MCP server for AI agents; --local keeps it to files in this folder
  willitprint serve [HOST:PORT]  the web page and POST /check on this computer (127.0.0.1:8090)
  willitprint spec               what is checked, and the limits

Exit code: 0 nothing found or only warnings, 1 it will fail, 2 the file could not be checked.
";

const SPEC: &str = "What is checked. x, y and z are where, in mm; layers count from 1. NAME for --set in brackets.

floating     plastic that starts in mid-air [floating=0.3,2 mm2]
overhang     a ledge held on one side only [overhang=3,8 mm]
long-bridge  a span held at both ends [bridge=40,100 mm]
tips-over    the weight of a part lies outside its foot, so it falls over while printing (always a failure)
weak-grip    a tall part on a small foot: pull on the first layer when the nozzle pushes the top with 1 N [grip=1.2,4 MPa]
too-quick    five or more layers in a row that take less than [cooling=3 s; 2 for ABS, ASA and PC] and stay soft
off-plate    printing past the edge of the plate, when the file names its size
first-layer  the print starts above the plate
cold         plastic pushed with the nozzle set under 150 C
thick-layer  layers thicker than 85% of the nozzle
below-plate  plastic pushed lower than the plate
hits-part    the nozzle prints over 1 mm lower than plastic that is already there
cut-off      the file has fewer layers than it says, or the slicer's last lines are missing
temperature  a nozzle temperature that the filament is not sold for, when the file names it
flow         more plastic a second than the filament's setting and a quarter, or else [flow=40 mm3/s]
stringing    ways of over 5 mm through the air without pulling the plastic back [strings=20 of them]
fan          PLA without its part fan, or ABS and ASA with it at more than 70%
changes-printer  M303, M500, M502 or M997: tunes a heater, saves or resets settings, or updates the firmware

Arc and wave overhangs, laid at 6 mm/s or less along what is already there, are no finding. macros_not_read lists commands
such as START_PRINT that the printer explains and the file does not.

A model that is not sliced yet (.stl, .3mf, .obj, .glb) is checked as solid plastic in 0.2 mm layers, the way it lies and
without supports: floating, overhang, long-bridge, tips-over and weak-grip as above, and
thin-wall    a wall thinner than one line of plastic [wall=0.4,0.1 mm: less is worse]
narrow-gap   a gap so narrow that both sides may stick together [gap=0.25 mm]
open-mesh    edges where the surface does not close
inside-out   a piece with its surface turned inwards, which a slicer may leave out
best_way_up  turns around X, then Y, that give a better verdict or much less support; null when it lies well, or is over 400 mm

A finding on a model with several parts names the part. model_parts lists them with size, volume and how the surface is:
triangles, pieces that do not touch, holes right through (null when the surface is open), open edges, and edges that more
than two faces share. With --each a part is checked alone.

With --printer:
too-big      the model does not fit the plate however it is turned on it, or is too tall
wrong-printer  the file is sliced for another nozzle or plate
too-tall, blocked-corner, layer-height  outside of what the printer can do
off-plate and thick-layer use the printer where the file does not say

With --fit A,B=KIND, for parts saved where they go together. The gap is measured between faces that look at each other:
overlap      the parts run into each other
tight-fit    more than 0.04 mm less than the fit needs; loose-fit more than 0.10 mm above it
no-fit       the parts are not within 1 mm of each other
Gaps in mm at each side: press 0.05, snug 0.10, slide 0.20, free 0.35. Change them with --clearance; without it, those that
print3d keeps in ~/print3d/fits.json (or $PRINT3D_FITS) are used when the file is there.

With --model, a sliced file against the model it was made from:
not-the-model  another height or width; turned on the plate is fine
missing-part   another number of things on the plate

It reads what the file tells. It cannot see wet filament, a dirty plate, a clogged nozzle or a wrong first-layer height.
floating, overhang, tips-over, off-plate, first-layer and cold are measured; weak-grip, too-quick, narrow-gap, temperature, flow, stringing and fan are rules of thumb.
";

const TOOLS: &str = r#"[{"name":"check","description":"Check a 3D print for failures before printing: a sliced file (.gcode, .bgcode, sliced .3mf) or a model before slicing (.stl, .3mf, .obj, .glb). Finds parts that start in mid-air, ledges, long bridges, tipping over, weak grip, soft layers, wrong temperatures, flow and cut-off files; in models also thin walls, narrow gaps, open meshes and the best way up. Can also check against a printer, measure how parts fit, and compare a sliced file with its model. Returns JSON: verdict (ok, risky, fail) and findings with layer, position, measured value and fix.","inputSchema":{"type":"object","properties":{"path":{"type":"string","description":"the file"},"gcode":{"type":"string","description":"G-code text, instead of path"},"material":{"type":"string","description":"PLA, PETG, ABS..., when the file does not say"},"limits":{"type":"object","description":"changed limits, such as {\"overhang\":\"4,10\"}; see spec","additionalProperties":{"type":"string"}},"printer":{"description":"a printer to check against: a key such as a1 (spec lists them) or {bed_mm:[x,y,z],nozzle_mm}","type":["string","object"]},"each":{"type":"boolean","description":"check the parts of a model one by one"},"fits":{"type":"array","items":{"type":"string"},"description":"gaps to measure between named parts, such as \"Lid,Box=slide\"; press, snug, slide or free"},"clearance_mm":{"type":"object","description":"gap at each side for a fit, such as {\"slide\":0.15}","additionalProperties":{"type":"number"}},"model":{"type":"string","description":"for a sliced file: path of the model it should be"},"picture":{"type":"boolean","description":"also return a picture with the problems ringed"}}},"annotations":{"readOnlyHint":true}},{"name":"spec","description":"What is checked and the limits that can be changed","inputSchema":{"type":"object","properties":{}},"annotations":{"readOnlyHint":true}}]"#;

const PAGE: &str = include_str!("../web/index.html");
const WASM: &[u8] = include_bytes!("../web/willitprint.wasm");

fn set(lim: &mut Limits, name: &str, v: &str) -> Result<(), String> {
    let bad = || format!("--set {name}={v}: give a number, or two as WARN,FAIL");
    let n: Vec<f32> = v.split(',').map(|x| x.trim().parse()).collect::<Result<_, _>>().map_err(|_| bad())?;
    if n.is_empty() || n.len() > 2 || n.iter().any(|x| !x.is_finite() || *x < 0.0) {
        return Err(bad());
    }
    let pair = match name {
        "overhang" => &mut lim.overhang,
        "bridge" => &mut lim.bridge,
        "floating" => &mut lim.floating,
        "grip" => &mut lim.grip,
        // Here less is worse.
        "wall" => {
            lim.wall = [n[0], n.get(1).copied().unwrap_or(lim.wall[1]).min(n[0])];
            return Ok(());
        }
        "gap" => {
            lim.gap = n[0];
            return Ok(());
        }
        "cooling" => {
            lim.cooling = n[0];
            return Ok(());
        }
        "flow" => {
            lim.flow = n[0];
            return Ok(());
        }
        "strings" => {
            lim.strings = n[0];
            return Ok(());
        }
        _ => {
            return Err(format!(
                "no limit {name}; there are overhang, bridge, floating, grip, cooling, wall, gap, flow and strings"
            ));
        }
    };
    pair[0] = n[0];
    // One number moves the warning, and the failure with it if that would come first.
    pair[1] = n.get(1).copied().unwrap_or(pair[1].max(n[0]));
    Ok(())
}

fn run(data: &[u8], material: Option<&str>, limits: &[(String, String)], extra: &Job) -> Result<Checked, String> {
    let limits = |p: &mut Print| {
        if let Some(m) = material {
            p.material = m.to_ascii_uppercase();
        }
        let mut lim = Limits::of(&p.material);
        for (k, v) in limits {
            set(&mut lim, k, v)?;
        }
        Ok(lim)
    };
    job::run(data, limits, extra)
}

/// The clearances that print3d found on this computer, if it has any.
fn own_clearance() -> Result<Clearance, String> {
    let home = || std::env::var("USERPROFILE").or(std::env::var("HOME")).map(|h| format!("{h}/print3d/fits.json"));
    let Ok(path) = std::env::var("PRINT3D_FITS").or_else(|_| home()) else { return Ok(Clearance::default()) };
    std::fs::read_to_string(&path).map_or(Ok(Clearance::default()), |s| Clearance::read(&s).map_err(|e| format!("{path}: {e}")))
}

fn spec() -> String {
    let list: Vec<_> = printer::known().iter().map(|p| format!("{:<20} {}: {:.0} x {:.0} x {:.0} mm, {} mm nozzle", p.key, p.name, p.bed[0], p.bed[1], p.bed[2], p.nozzle)).collect();
    format!("{SPEC}\nPrinters:\n{}\n", list.join("\n"))
}

fn html(name: &str, p: &Print, r: &Report, report: &str) -> String {
    use std::fmt::Write;
    let Some((head, tail)) = PAGE.split_once("/*DATA*/null") else { return PAGE.to_owned() };
    let name = willitprint::json::quote(name);
    let lines = mcp::base64(&view::pack(p, r));
    let mut page = String::with_capacity(head.len() + tail.len() + name.len() + report.len() + lines.len() + 24);
    page.push_str(head);
    write!(page, "{{name:{name},report:{report},lines:\"{lines}\"}}").unwrap();
    page.push_str(tail);
    page
}

/// Is `path` inside the current folder?
fn local(path: &str) -> bool {
    let full = |p: &str| std::fs::canonicalize(p).ok();
    matches!((full(path), full(".")), (Some(p), Some(d)) if p.starts_with(&d))
}

fn agent(only_local: bool) {
    mcp::serve("willitprint", "Checks 3D prints, sliced or not. Call check with the path of a model or G-code file, fix what it finds and check again.", TOOLS, |name, a| match name {
        "spec" => Ok(vec![Content::Text(spec())]),
        "check" => {
            let data = match (a.get("path").str(), a.get("gcode").str()) {
                (Some(p), _) if only_local && !local(p) => return Err(format!("{p} is not in this folder")),
                (Some(p), _) => std::fs::read(p).map_err(|e| format!("{p}: {e}"))?,
                (_, Some(g)) => g.as_bytes().to_vec(),
                _ => return Err("give path or gcode".into()),
            };
            let limits: Vec<_> = if let Json::Map(m) = a.get("limits") { m.iter().map(|(k, v)| (k.clone(), v.str().map_or(v.to_string(), String::from))).collect() } else { vec![] };
            let mut extra = Job::read(a)?;
            if *a.get("clearance_mm") == Json::Null && !extra.fits.is_empty() {
                extra.clearance = own_clearance()?;
            }
            let model = match a.get("model").str() {
                Some(p) if only_local && !local(p) => return Err(format!("{p} is not in this folder")),
                Some(p) => Some(std::fs::read(p).map_err(|e| format!("{p}: {e}"))?),
                None => None,
            };
            extra.against = model.as_deref();
            let c = run(&data, a.get("material").str(), &limits, &extra)?;
            let mut o = vec![Content::Text(c.to_json())];
            if *a.get("picture") == Json::Bool(true) {
                o.push(Content::Png(view::picture(&c.print, &c.report, 900, 700)));
            }
            Ok(o)
        }
        _ => Err(format!("no tool {name}")),
    });
}

fn answer(method: &str, path: &str, body: &[u8]) -> Reply {
    match (method, path) {
        ("GET", "/") => Reply(200, "text/html; charset=utf-8", PAGE.into()),
        ("GET", "/willitprint.wasm") => Reply(200, "application/wasm", WASM.into()),
        ("GET", "/health") => Reply::health(),
        ("GET", "/spec") => Reply(200, "text/plain; charset=utf-8", spec().into()),
        ("POST", "/check") => match run(body, None, &[], &Job::default()) {
            Ok(c) => Reply(200, "application/json", c.to_json().into()),
            Err(e) => Reply(400, "application/json", format!("{{\"error\":{}}}", willitprint::json::quote(&e)).into()),
        },
        _ => Reply(404, "text/plain", b"not here".to_vec()),
    }
}

fn main() -> ExitCode {
    match cli(std::env::args().skip(1).collect()) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("willitprint: {e}");
            ExitCode::from(2)
        }
    }
}

fn cli(args: Vec<String>) -> Result<ExitCode, String> {
    match args.first().map(|s| s.as_str()) {
        None | Some("help" | "--help" | "-h") => print!("{HELP}"),
        Some("--version" | "-V") => println!("willitprint {}", env!("CARGO_PKG_VERSION")),
        Some("spec") => print!("{}", spec()),
        Some("printers") => print!("{}", spec().split_once("Printers:\n").unwrap().1),
        Some("coupon") => {
            let to = args.get(1).ok_or("name the STL file to write")?;
            let tris: Vec<_> = printer::coupon().into_iter().flat_map(|p| p.tris).collect();
            std::fs::write(to, willitprint::model::to_stl(&tris)).map_err(|e| format!("{to}: {e}"))?;
            println!("{to}: print it as it lies. Each ring has a notch for every 0.05 mm of gap at each side.\nThe tightest ring that the pin goes into with a push is press, with a firm hand snug, and that it slides in slide;\nthe one it drops through is free. Give them as --clearance press=0.05,snug=0.1,slide=0.2,free=0.35");
        }
        Some("mcp") => agent(args.iter().any(|a| a == "--local")),
        Some("serve") => {
            let addr = args.get(1).map_or("127.0.0.1:8090", |s| s);
            http::serve(addr, answer).map_err(|e| format!("{addr}: {e}"))?;
        }
        _ => return files(args),
    }
    Ok(ExitCode::SUCCESS)
}

fn files(args: Vec<String>) -> Result<ExitCode, String> {
    let (mut list, mut limits) = (vec![], vec![]);
    let (mut json, mut strict, mut png, mut page, mut turned, mut material) = (false, false, None, None, None, None);
    let (mut extra, mut clearance, mut model) = (Job::default(), None, None);
    let text = |p: &str| std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"));
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        let mut next = || it.next().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--json" => json = true,
            "--strict" => strict = true,
            "--png" => png = Some(next()?),
            "--html" => page = Some(next()?),
            "--turned" => turned = Some(next()?),
            "--material" => material = Some(next()?),
            "--each" => extra.each = true,
            "--printer" => {
                let v = next()?;
                extra.printer = Some(printer::find(&if v.ends_with(".json") { text(&v)? } else { v })?);
            }
            "--fit" => extra.fits.push(Fit::read(&next()?)?),
            "--clearance" => {
                let v = next()?;
                clearance = Some(Clearance::read(&if v.ends_with(".json") { text(&v)? } else { v })?);
            }
            "--model" => {
                let v = next()?;
                model = Some(std::fs::read(&v).map_err(|e| format!("{v}: {e}"))?);
            }
            "--set" => {
                let v = next()?;
                let (k, v) = v.split_once('=').ok_or("--set needs NAME=VALUE")?;
                set(&mut Limits::of(""), k, v)?;
                limits.push((k.to_string(), v.to_string()));
            }
            a if a.starts_with("--") => return Err(format!("no option {a}; see willitprint --help")),
            _ => list.push(a),
        }
    }
    if list.is_empty() {
        return Err("name a file to check".into());
    }
    if list.len() > 1 && (png.is_some() || page.is_some() || turned.is_some()) {
        return Err("--png, --html and --turned take one file at a time".into());
    }
    let folder = turned.as_ref().is_some_and(|t| t.ends_with(['/', '\\']));
    if turned.is_some() && extra.each != folder {
        return Err("--turned OUT.stl turns the whole model; with --each name a folder instead: --turned OUT/".into());
    }
    extra.clearance = match clearance {
        Some(c) => c,
        None if extra.fits.is_empty() => Clearance::default(),
        None => own_clearance()?,
    };
    extra.against = model.as_deref();
    let mut worst = 0;
    for f in list {
        let data = if f == "-" {
            let mut d = vec![];
            std::io::stdin().read_to_end(&mut d).map(|_| d)
        } else {
            std::fs::read(&f)
        };
        let c = match data.map_err(|e| e.to_string()).and_then(|d| run(&d, material.as_deref(), &limits, &extra)) {
            Ok(x) => x,
            Err(e) => {
                if json {
                    println!("{{\"file\":{},\"error\":{}}}", willitprint::json::quote(&f), willitprint::json::quote(&e));
                }
                eprintln!("{f}: {e}");
                worst = 2;
                continue;
            }
        };
        let (p, r) = (&c.print, &c.report);
        let report = if json || page.is_some() { c.to_json() } else { String::new() };
        if json {
            println!("{{\"file\":{},{}", willitprint::json::quote(&f), &report[1..]);
        } else {
            print!("{}", c.to_text(&f));
        }
        let save = |to: &str, d: &[u8]| std::fs::write(to, d).map_err(|e| format!("{to}: {e}"));
        if let Some(to) = &png {
            save(to, &view::picture(p, r, 1200, 900))?;
        }
        if let Some(to) = &page {
            save(to, html(&f, p, r, &report).as_bytes())?;
        }
        if let Some(to) = turned.as_ref().filter(|_| folder) {
            std::fs::create_dir_all(to).map_err(|e| format!("{to}: {e}"))?;
            let l = c.turned_parts();
            if l.is_empty() {
                return Err(format!("{f} has one part only: use --turned OUT.stl without --each"));
            }
            for (name, count, d) in l {
                save(&format!("{to}{name}"), &d)?;
                if !json {
                    println!("  saved {to}{name}{}", if count > 1 { format!(", to print {count} times") } else { String::new() });
                }
            }
        } else if let Some(to) = &turned {
            save(to, &c.turned().ok_or(format!("{f} is sliced already: --turned is for models"))?)?;
        }
        let bad = r.verdict() == "fail" || strict && r.verdict() == "risky";
        worst = worst.max(bad as u8);
    }
    Ok(ExitCode::from(worst))
}
