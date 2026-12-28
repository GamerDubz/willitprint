//! Reads sliced files: what is laid down where, whichever slicer wrote it.

use crate::{bgcode, zip};

/// One straight line of plastic.
#[derive(Clone, Copy, Debug)]
pub struct Line {
    pub a: [f32; 2],
    pub b: [f32; 2],
    pub width: f32,
    pub support: bool,
}

/// Everything laid down at one height, in the order it is printed.
#[derive(Clone, Debug, Default)]
pub struct Layer {
    /// Height of its top and how thick it is, in mm.
    pub z: f32,
    pub height: f32,
    /// Height of its underside where it starts.
    pub bottom: f32,
    /// Its lines are `lines[from..to]`.
    pub from: usize,
    pub to: usize,
    pub seconds: f32,
    pub volume: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Print {
    pub lines: Vec<Line>,
    pub layers: Vec<Layer>,
    pub slicer: String,
    pub material: String,
    /// x0, y0, x1, y1 of the plate, if the file says.
    pub bed: Option<[f32; 4]>,
    pub nozzle: Option<f32>,
    /// The first line of the file that pushes plastic with the nozzle set too cold, and that temperature.
    pub cold: Option<(usize, f32)>,
    pub seconds: f32,
    /// The coolest and the hottest the nozzle is set to while it prints.
    pub heat: [f32; 2],
    /// The most plastic pushed in a second, in mm3, and the layer it is in.
    pub flow: (f32, usize),
    /// What the slicer allows for this filament.
    pub most_flow: Option<f32>,
    /// How fast the part fan runs on average after the first layers, 0 to 1. None when the file never names it.
    pub fan: Option<f32>,
    /// Ways of the nozzle over 5 mm without pulling the plastic back: layer, from, to.
    pub drags: Vec<(u32, [f32; 2], [f32; 2])>,
    /// Lines laid as slowly as only arc and wave overhangs are: from, to.
    pub slow: Vec<[usize; 2]>,
    /// The first line that prints below the plate, and how low.
    pub below: Option<(usize, f32)>,
    /// Lines with a command that changes the printer itself, and what it does.
    pub changes: Vec<(usize, String)>,
    /// Commands that are macros of the printer, which the file does not explain.
    pub macros: Vec<String>,
    /// Why the file looks cut off.
    pub cut: Option<String>,
}

/// Reads a number; returns it and what follows.
#[inline]
fn number(b: &[u8]) -> (f64, &[u8]) {
    let neg = b.first() == Some(&b'-');
    let mut i = (neg || b.first() == Some(&b'+')) as usize;
    const LIMIT: u64 = 1 << 56;
    let mut v = 0u64;
    while let Some(&digit @ b'0'..=b'9') = b.get(i) {
        if v < LIMIT {
            v = v * 10 + (digit - b'0') as u64;
        }
        i += 1;
    }
    let mut scale = 1u64;
    if b.get(i) == Some(&b'.') {
        i += 1;
        while let Some(&digit @ b'0'..=b'9') = b.get(i) {
            if v < LIMIT && scale < LIMIT {
                v = v * 10 + (digit - b'0') as u64;
                scale *= 10;
            }
            i += 1;
        }
    }
    let v = v as f64 / scale as f64;
    (if neg { -v } else { v }, &b[i..])
}

/// `10,20x30...`: the first number of a setting that may hold one per nozzle.
fn first_number(s: &str) -> Option<f32> {
    let s = s.trim_start_matches(['"', '[', ' ']);
    s.starts_with(|c: char| c.is_ascii_digit()).then(|| number(s.as_bytes()).0 as f32)
}

pub fn read(data: &[u8]) -> Result<Print, String> {
    if data.starts_with(b"PK") {
        let g = zip::find(data, |n| n.ends_with(".gcode")).ok_or("this 3MF is not sliced: slice it first, then save the sliced file (.gcode or .gcode.3mf)")?;
        return parse(&g);
    }
    if data.starts_with(b"GCDE") {
        return parse(&bgcode::text(data)?);
    }
    parse(data)
}

fn parse(data: &[u8]) -> Result<Print, String> {
    let mut p = Print::default();
    let (mut pos, mut e, mut offset, mut offset_e) = ([0f64; 3], 0f64, [0f64; 3], 0f64);
    let (mut abs, mut abs_e, mut unit, mut feed, mut accel) = (true, true, 1f64, 1500f64, 1000f64);
    let (mut filament, mut hot, mut heated) = (1.75f64, 0f32, false);
    // Lines before the first mark of a feature or layer are the machine's own warming up and priming.
    let marked = has_feature_mark(data);
    let (mut own, mut support, mut fresh, mut spiral) = (!marked, false, true, false);
    let (mut height, mut last_height, mut ahead) = (None::<f32>, 0.2f32, [0f64; 2]);
    // Where the layer began: a vase climbs within a layer, so the next one starts where it ended.
    let mut start = 0f32;
    let (mut lines, mut at) = (0usize, 0usize);
    // Is the plastic pulled back, how fast the fan runs, its time on and the time it was looked at.
    let (mut back, mut fan, mut blown, mut watched, mut named) = (true, 0f32, 0f32, 0f32, false);
    // Layers that are marked and that are announced, and whether the slicer's settings or its last mark came.
    let (mut marks, mut told, mut closed, mut open) = (0usize, 0usize, false, false);
    while at < data.len() {
        let end = memchr(b'\n', &data[at..]).map_or(data.len(), |n| at + n);
        let line = data[at..end].trim_ascii();
        at = end + 1;
        lines += 1;
        let Some(&c) = line.first() else { continue };
        if c == b';' {
            let Ok(t) = std::str::from_utf8(&line[1..]) else { continue };
            let t = t.trim_start();
            if let Some(kind) = t.strip_prefix("TYPE:").or_else(|| t.strip_prefix("FEATURE:")) {
                let kind = kind.trim().to_ascii_lowercase();
                own = kind != "custom";
                support = kind.starts_with("support");
            } else if t.starts_with("LAYER_CHANGE") || t.starts_with("CHANGE_LAYER") || t.starts_with("LAYER:") {
                own |= t.starts_with("LAYER:");
                fresh = true;
                marks += 1;
            } else if let Some(v) = t
                .strip_prefix("HEIGHT:")
                .or_else(|| t.strip_prefix("LAYER_HEIGHT:"))
            {
                height = first_number(v.trim());
            } else if t.starts_with("End of Gcode") || t.starts_with("EXECUTABLE_BLOCK_END") || t.starts_with("filament end gcode") && marked && at > data.len() / 2 {
                own = false;
                closed = true;
            } else if t.starts_with("EXECUTABLE_BLOCK_START") {
                open = true;
            } else if let Some(n) = t
                .strip_prefix("LAYER_COUNT:")
                .or_else(|| t.strip_prefix("total layer number:"))
            {
                told += n.trim().parse::<usize>().unwrap_or(0);
            } else if let (true, Some(v)) = (
                p.slicer.is_empty(),
                t.strip_prefix("generated by ")
                    .or_else(|| t.strip_prefix("Generated with ")),
            ) {
                p.slicer = v.split(" on ").next().unwrap_or("").to_string();
            } else if p.slicer.is_empty() && lines < 9 && (t.starts_with("BambuStudio") || t.starts_with("OrcaSlicer")) {
                p.slicer = t.to_string();
            } else if let Some((k, v)) = t.split_once(['=', ':']) {
                setting(&mut p, k.trim(), v.trim(), &mut filament);
                closed |= k.trim() == "filament_type";
            }
            continue;
        }
        if !line.get(1).is_some_and(|c| c.is_ascii_digit()) {
            named_command(line, &mut p.macros);
            continue;
        }
        let (code, mut rest) = number(&line[1..]);
        let code = code as i32;
        // X Y Z E F S I J R of this line.
        let mut v = [f64::NAN; 9];
        let moves = c | 32 == b'g' && matches!(code, 0..=3 | 92);
        let used = moves || c | 32 == b'm' && matches!(code, 104 | 109 | 204) || c | 32 == b'g' && code == 4;
        loop {
            if !used {
                break;
            }
            let Some(i) = rest.iter().position(|c| !matches!(c, b' ' | b'\t')) else { break };
            let k = match rest[i] | 32 {
                b'x' => 0,
                b'y' => 1,
                b'z' => 2,
                b'e' => 3,
                b'f' => 4,
                b's' | b'p' => 5,
                b'i' => 6,
                b'j' => 7,
                b'r' => 8,
                b';' => break,
                _ => 9,
            };
            let (n, r) = number(&rest[i + 1..]);
            if k < 9 {
                v[k] = n;
            }
            rest = r;
        }
        match (c | 32, code) {
            (b'g', 0..=3) => {
                if v[4] > 0.0 {
                    feed = v[4] * unit;
                }
                let mut to = pos;
                for i in 0..3 {
                    if !v[i].is_nan() {
                        to[i] = v[i] * unit + if abs { offset[i] } else { pos[i] };
                    }
                }
                let to_e = if v[3].is_nan() { e } else { v[3] * unit + if abs_e { offset_e } else { e } };
                let push = to_e - e;
                e = to_e;
                let from = std::mem::replace(&mut pos, to);
                let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
                let flat = if dx == 0.0 { dy.abs() } else if dy == 0.0 { dx.abs() } else { dx.hypot(dy) };
                let arc = (code >= 2).then(|| arc(from, to, &v, unit, code == 2)).flatten();
                let long = arc.map_or(flat, |a| a.1.abs() * a.2);
                // Time: slowing to a stop for sharp corners, straight through gentle ones.
                let speed = (feed / 60.0).max(0.1);
                let whole = long.max((to[2] - from[2]).abs()).max(if flat < 1e-9 { push.abs() } else { 0.0 });
                let mut secs = whole / speed;
                if flat > 1e-9 {
                    let turn = (dx * ahead[0] + dy * ahead[1]) / flat;
                    ahead = [dx / flat, dy / flat];
                    if turn < 0.7 {
                        secs += (speed / accel).min((whole / accel).sqrt());
                    }
                }
                p.seconds += secs as f32;
                if let (Some(l), true) = (p.layers.last_mut(), own) {
                    l.seconds += secs as f32;
                    if p.layers.len() > 3 {
                        watched += secs as f32;
                        blown += secs as f32 * fan;
                    }
                }
                if push < 0.0 {
                    back = true;
                } else if push == 0.0 && long > 5.0 && !back && !fresh && own && p.layers.len() > 1
                {
                    p.drags.push((
                        p.layers.len() as u32 - 1,
                        [from[0] as f32, from[1] as f32],
                        [to[0] as f32, to[1] as f32],
                    ));
                }
                if push <= 0.0 || long < 1e-4 || !own {
                    continue;
                }
                if ![to[0], to[1], to[2]].iter().all(|v| v.abs() < 1e5) {
                    return Err(format!("line {lines}: the position is far outside any printer"));
                }
                if heated && hot < 150.0 && p.cold.is_none() {
                    p.cold = Some((lines, hot));
                }
                back = false;
                if heated && hot >= 150.0 {
                    p.heat = if p.heat[1] == 0.0 {
                        [hot; 2]
                    } else {
                        [p.heat[0].min(hot), p.heat[1].max(hot)]
                    };
                }
                let z = to[2] as f32;
                if z < -0.02 && p.below.is_none() {
                    p.below = Some((lines, z));
                }
                spiral = to[2] != from[2] && (spiral || !fresh);
                let new = match p.layers.last() {
                    Some(l) if !fresh => (z - l.z).abs() > 0.005 && !spiral,
                    _ => true,
                };
                if new {
                    // Two marks at one height are one layer, unless it starts over for the next object.
                    let below = p.layers.last().map_or(0.0, |l| l.z);
                    if p.layers.is_empty() || (z - below).abs() > 0.005 || below - start > 0.005 {
                        start = z;
                        let step = z - below;
                        let h = height.unwrap_or(if step > 0.04 && step < 1.0 { step } else { last_height.min(z) });
                        last_height = h.clamp(0.02, 1.5);
                        p.layers.push(Layer { z, height: last_height, bottom: z - last_height, from: p.lines.len(), to: 0, seconds: secs as f32, volume: 0.0 });
                    }
                    fresh = false;
                }
                let layer = p.layers.len() - 1;
                let l = &mut p.layers[layer];
                l.z = l.z.max(z);
                let vol = push * filament * filament * std::f64::consts::FRAC_PI_4;
                l.volume += vol as f32;
                // Shorter lines never reach the speed that is asked for.
                if long > 5.0 {
                    let flow = (vol / long * speed) as f32;
                    if flow > p.flow.0 {
                        p.flow = (flow, layer);
                    }
                }
                let first = p.lines.len();
                let width = (vol / (long * l.height as f64)).clamp(0.2, 1.5) as f32;
                let mut a = [from[0] as f32, from[1] as f32];
                let mut put = |b: [f32; 2]| {
                    p.lines.push(Line { a, b, width, support });
                    a = b;
                };
                if let Some((c, sweep, r)) = arc {
                    let n = ((sweep.abs() * r / 0.5) as usize).clamp(2, 720);
                    let start = (from[1] - c[1]).atan2(from[0] - c[0]);
                    for i in 1..n {
                        let t = start + sweep * i as f64 / n as f64;
                        put([(c[0] + r * t.cos()) as f32, (c[1] + r * t.sin()) as f32]);
                    }
                }
                put([to[0] as f32, to[1] as f32]);
                l.to = p.lines.len();
                if speed <= 6.0 {
                    match p.slow.last_mut() {
                        Some(s) if s[1] == first => s[1] = l.to,
                        _ => p.slow.push([first, l.to]),
                    }
                }
            }
            (b'g', 10) if !line.contains(&b'P') => back = true,
            (b'g', 4) if !v[5].is_nan() => {
                // P is milliseconds, S seconds; long waits are for heating, not for the layer.
                let s = if line.contains(&b'P') { v[5] / 1000.0 } else { v[5] };
                p.seconds += s as f32;
                if let Some(l) = p.layers.last_mut() {
                    l.seconds += s as f32;
                }
            }
            (b'g', 20) => unit = 25.4,
            (b'g', 21) => unit = 1.0,
            (b'g', 28) => pos = if line.len() < 5 { [0.0; 3] } else { pos },
            (b'g', 90) => (abs, abs_e) = (true, true),
            (b'g', 91) => (abs, abs_e) = (false, false),
            (b'g', 92) => {
                for i in 0..3 {
                    if !v[i].is_nan() {
                        offset[i] = pos[i] - v[i] * unit;
                    }
                }
                if !v[3].is_nan() {
                    offset_e = e - v[3] * unit;
                }
            }
            (b'm', 82) => abs_e = true,
            (b'm', 83) => abs_e = false,
            (b'm', 104 | 109) if !v[5].is_nan() => {
                hot = v[5] as f32;
                heated = true;
            }
            (b'm', 204) if v[5] > 1.0 => accel = v[5],
            // P names the fan: none, 0 and, on Bambu Lab's printers, 1 is the one that cools the part.
            (b'm', 106) if word(line, b'P').is_none_or(|p| p < 2.0) => {
                fan = (word(line, b'S').unwrap_or(255.0) / 255.0).clamp(0.0, 1.0) as f32;
                named = true;
            }
            (b'm', 107) => (fan, named) = (0.0, true),
            (b'm', 303 | 500 | 502 | 997) if p.changes.len() < 8 => p.changes.push((
                lines,
                match code {
                    303 => "M303 starts tuning a heater",
                    500 => "M500 overwrites the settings saved in the printer",
                    502 => "M502 puts the printer back to its factory settings",
                    _ => "M997 starts a firmware update",
                }
                .into(),
            )),
            _ => {}
        }
    }
    if p.lines.is_empty() {
        return Err("no printing moves found: is this a sliced file (.gcode or .gcode.3mf)?".into());
    }
    p.fan = (named && watched > 0.0).then_some(blown / watched);
    p.cut = if told > 0 && marks < told {
        Some(format!("it has {marks} of {told} layers"))
    } else if (open || p.slicer.starts_with("PrusaSlicer") || p.slicer.starts_with("SuperSlicer"))
        && !closed
    {
        Some("what the slicer writes at the end is missing".into())
    } else {
        None
    };
    Ok(p)
}

/// The number behind a letter, on a line without its comment.
fn word(line: &[u8], k: u8) -> Option<f64> {
    let line = line.split(|&c| c == b';').next()?;
    let i = line.iter().position(|c| c.to_ascii_uppercase() == k)?;
    Some(number(&line[i + 1..]).0)
}

/// A line that is no G-code by number is a macro, unless it is one of Klipper's own settings.
fn named_command(line: &[u8], macros: &mut Vec<String>) {
    let name: String = line
        .iter()
        .take_while(|c| c.is_ascii_alphanumeric() || **c == b'_')
        .map(|&c| c as char)
        .collect();
    let own = [
        "SET_",
        "EXCLUDE_OBJECT",
        "BED_MESH",
        "TURN_OFF",
        "QUAD_GANTRY",
        "SKEW_",
    ]
    .iter()
    .any(|s| name.starts_with(s));
    if name.len() > 2
        && !own
        && name.contains(|c: char| c.is_ascii_alphabetic())
        && macros.len() < 8
        && !macros.contains(&name)
    {
        macros.push(name);
    }
}

/// The centre, the signed angle turned and the radius of a G2 or G3.
fn arc(a: [f64; 3], b: [f64; 3], v: &[f64; 9], unit: f64, clockwise: bool) -> Option<([f64; 2], f64, f64)> {
    let c = if v[6].is_nan() && v[7].is_nan() {
        let (r, dx, dy) = (v[8] * unit, b[0] - a[0], b[1] - a[1]);
        let d = dx.hypot(dy);
        let h = (r * r - d * d / 4.0).max(0.0).sqrt() / d * if clockwise == (r > 0.0) { -1.0 } else { 1.0 };
        [a[0] + dx / 2.0 - dy * h, a[1] + dy / 2.0 + dx * h]
    } else {
        let or0 = |v: f64| if v.is_nan() { 0.0 } else { v * unit };
        [a[0] + or0(v[6]), a[1] + or0(v[7])]
    };
    let r = (a[0] - c[0]).hypot(a[1] - c[1]);
    let mut t = (b[1] - c[1]).atan2(b[0] - c[0]) - (a[1] - c[1]).atan2(a[0] - c[0]);
    if clockwise && t > -1e-9 {
        t -= std::f64::consts::TAU;
    } else if !clockwise && t < 1e-9 {
        t += std::f64::consts::TAU;
    }
    (r.is_finite() && r < 1e4).then_some((c, t, r))
}

fn setting(p: &mut Print, k: &str, v: &str, filament: &mut f64) {
    match k {
        "filament_type" => {
            p.material = v
                .split([';', ','])
                .next()
                .unwrap_or("")
                .trim_matches('"')
                .to_ascii_uppercase()
        }
        "filament_max_volumetric_speed" => p.most_flow = first_number(v).filter(|v| *v > 0.0),
        "nozzle_diameter" => p.nozzle = first_number(v),
        "filament_diameter" => {
            if let Some(d) = first_number(v).filter(|d| (1.0..4.0).contains(d)) {
                *filament = d as f64;
            }
        }
        "bed_shape" | "printable_area" => {
            let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
            for (x, y) in v.split(',').filter_map(|s| s.trim().split_once('x')) {
                let (Ok(x), Ok(y)) = (x.parse::<f32>(), y.parse::<f32>()) else { return };
                b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
            }
            if b[2] > b[0] && b[3] > b[1] {
                p.bed = Some(b);
            }
        }
        _ => {}
    }
}

fn has_feature_mark(b: &[u8]) -> bool {
    let mut at = 0;
    while let Some(n) = memchr(b'\n', &b[at..]) {
        at += n + 1;
        if let Some(comment) = b[at..].strip_prefix(b";")
            && (comment.starts_with(b"TYPE:") || comment.starts_with(b" FEATURE:")
                || comment.starts_with(b"LAYER:") || comment.starts_with(b"LAYER_CHANGE"))
        {
            return true;
        }
    }
    false
}

/// The first `c`, eight bytes at a time.
#[inline]
fn memchr(c: u8, b: &[u8]) -> Option<usize> {
    const LOW: u64 = 0x0101_0101_0101_0101;
    let mut i = 0;
    while let Some(w) = b.get(i..i + 8) {
        let x = u64::from_le_bytes(w.try_into().unwrap()) ^ (LOW * c as u64);
        let hit = x.wrapping_sub(LOW) & !x & (LOW << 7);
        if hit != 0 {
            return Some(i + hit.trailing_zeros() as usize / 8);
        }
        i += 8;
    }
    b[i..].iter().position(|&x| x == c).map(|n| i + n)
}

#[cfg(test)]
mod tests {
    use super::{has_feature_mark, number};

    #[test]
    fn number_consumes_only_one_decimal_and_retains_negative_zero() {
        assert_eq!(number(b"-.25.1Z"), (-0.25, &b".1Z"[..]));
        assert_eq!(number(b"+19.X"), (19.0, &b"X"[..]));
        assert_eq!(number(b"-0Y").0.to_bits(), (-0.0f64).to_bits());
        assert_eq!(number(b"0.000000000000000000123Z"), (0.0, &b"Z"[..]));
    }

    #[test]
    fn priming_exclusion_keeps_the_same_feature_markers() {
        for mark in ["TYPE:WALL", " FEATURE:Support", "LAYER:0", "LAYER_CHANGE"] {
            assert!(has_feature_mark(format!("G28\r\n;{mark}").as_bytes()));
            assert!(!has_feature_mark(format!(";{mark}\r\nG28").as_bytes()));
        }
        assert!(!has_feature_mark(b"G1 ;LAYER:0\n; TYPE:WALL"));
    }
}
