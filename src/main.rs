//! The command line, the MCP server and the web server.

use std::io::Read;
use std::process::ExitCode;
use willitprint::http::Reply;
use willitprint::json::Json;
use willitprint::mcp::{self, Content};
use willitprint::{Checked, Limits, Print, Report, check_file, http, view};

const HELP: &str = "willitprint: tells whether a 3D print will fail, before you print it

  willitprint FILE...            check .gcode or sliced .3mf files, or models before slicing
                                 (.stl, .3mf, .obj); - reads standard input
      --json                     one line of JSON for each file
      --png OUT.png              a picture with the problems ringed (red: failure, orange: warning)
      --html OUT.html            one web page with a 3D view, to open or send
      --turned OUT.stl           for a model: save it turned the best way up
      --material PLA             when the file does not say
      --set NAME=WARN[,FAIL]     change a limit; see `willitprint spec`
      --strict                   warnings count as failures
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

A model that is not sliced yet (.stl, .3mf, .obj) is checked as solid plastic in 0.2 mm layers, the way it lies and
without supports: floating, overhang, long-bridge, tips-over and weak-grip as above, and
thin-wall    a wall thinner than one line of plastic [wall=0.4,0.1 mm: less is worse]
narrow-gap   a gap so narrow that both sides may stick together [gap=0.25 mm]
open-mesh    edges where the surface does not close
best_way_up  turns around X, then Y, that give a better verdict or much less support; null when it lies well, or is over 400 mm

It reads what the file tells. It cannot see wet filament, a dirty plate, a clogged nozzle or a wrong first-layer height.
floating, overhang, tips-over, off-plate, first-layer and cold are measured; weak-grip, too-quick and narrow-gap are rules of thumb.
";

const TOOLS: &str = r#"[{"name":"check","description":"Check a 3D print for failures before printing: a sliced file (.gcode, sliced .3mf) or a model before slicing (.stl, .3mf, .obj). Finds parts that start in mid-air, ledges, long bridges, tipping over, weak grip, soft layers; in models also thin walls, narrow gaps, open meshes and the best way up. Returns JSON: verdict (ok, risky, fail) and findings with layer, position, measured value and fix.","inputSchema":{"type":"object","properties":{"path":{"type":"string","description":"the file"},"gcode":{"type":"string","description":"G-code text, instead of path"},"material":{"type":"string","description":"PLA, PETG, ABS..., when the file does not say"},"limits":{"type":"object","description":"changed limits, such as {\"overhang\":\"4,10\"}; see spec","additionalProperties":{"type":"string"}},"picture":{"type":"boolean","description":"also return a picture with the problems ringed"}}},"annotations":{"readOnlyHint":true}},{"name":"spec","description":"What is checked and the limits that can be changed","inputSchema":{"type":"object","properties":{}},"annotations":{"readOnlyHint":true}}]"#;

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
        _ => return Err(format!("no limit {name}; there are overhang, bridge, floating, grip, cooling, wall and gap")),
    };
    pair[0] = n[0];
    // One number moves the warning, and the failure with it if that would come first.
    pair[1] = n.get(1).copied().unwrap_or(pair[1].max(n[0]));
    Ok(())
}

fn run(data: &[u8], material: Option<&str>, limits: &[(String, String)]) -> Result<Checked, String> {
    check_file(data, |p| {
        if let Some(m) = material {
            p.material = m.to_ascii_uppercase();
        }
        let mut lim = Limits::of(&p.material);
        for (k, v) in limits {
            set(&mut lim, k, v)?;
        }
        Ok(lim)
    })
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
        "spec" => Ok(vec![Content::Text(SPEC.into())]),
        "check" => {
            let data = match (a.get("path").str(), a.get("gcode").str()) {
                (Some(p), _) if only_local && !local(p) => return Err(format!("{p} is not in this folder")),
                (Some(p), _) => std::fs::read(p).map_err(|e| format!("{p}: {e}"))?,
                (_, Some(g)) => g.as_bytes().to_vec(),
                _ => return Err("give path or gcode".into()),
            };
            let limits: Vec<_> = if let Json::Map(m) = a.get("limits") { m.iter().map(|(k, v)| (k.clone(), v.str().map_or(v.to_string(), String::from))).collect() } else { vec![] };
            let c = run(&data, a.get("material").str(), &limits)?;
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
        ("GET", "/spec") => Reply(200, "text/plain; charset=utf-8", SPEC.into()),
        ("POST", "/check") => match run(body, None, &[]) {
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
        Some("spec") => print!("{SPEC}"),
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
    let mut worst = 0;
    for f in list {
        let data = if f == "-" {
            let mut d = vec![];
            std::io::stdin().read_to_end(&mut d).map(|_| d)
        } else {
            std::fs::read(&f)
        };
        let c = match data.map_err(|e| e.to_string()).and_then(|d| run(&d, material.as_deref(), &limits)) {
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
        if let Some(to) = &turned {
            save(to, &c.turned().ok_or(format!("{f} is sliced already: --turned is for models"))?)?;
        }
        let bad = r.verdict() == "fail" || strict && r.verdict() == "risky";
        worst = worst.max(bad as u8);
    }
    Ok(ExitCode::from(worst))
}
