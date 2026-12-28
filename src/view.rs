//! Pictures of a print: a PNG, and the lines packed for the 3D view of the web page.

use crate::{Level, Print, Report, png};

/// Marks in the picture and in the packed lines.
const PART: u8 = 0;
const SUPPORT: u8 = 1;

/// Every line as six 16-bit numbers: x and y of both ends and z of the top in 0.02 mm from the corner of
/// the print, then its width in 0.02 mm, doubled, plus 1 for support.
pub fn pack(p: &Print, r: &Report) -> Vec<u8> {
    let mut o = Vec::with_capacity(p.lines.len() * 12);
    let u = |v: f32, i: usize| ((v - r.size[i]) * 50.0) as u16;
    for l in &p.layers {
        let z = ((l.z * 50.0) as u16).to_le_bytes();
        for k in &p.lines[l.from..l.to] {
            let [ax, ay, bx, by, width] = [
                u(k.a[0], 0), u(k.a[1], 1), u(k.b[0], 0), u(k.b[1], 1),
                (k.width * 50.0) as u16 * 2 + k.support as u16,
            ].map(u16::to_le_bytes);
            o.extend_from_slice(&[ax[0], ax[1], ay[0], ay[1], bx[0], bx[1], by[0], by[1], z[0], z[1], width[0], width[1]]);
        }
    }
    o
}

/// The print seen from the front right, with a red ring around everything found.
pub fn picture(p: &Print, r: &Report, w: usize, h: usize) -> Vec<u8> {
    let s = r.size;
    let mid = [(s[0] + s[3]) / 2.0, (s[1] + s[4]) / 2.0, s[5] / 2.0];
    let (sin, cos) = (0.5f32, 0.866f32);
    let (tilt, lift) = (0.45f32, 0.893f32);
    // Across, up, and towards the eye.
    let see = |x: f32, y: f32, z: f32| {
        let (x, y, z) = (x - mid[0], y - mid[1], z - mid[2]);
        let back = x * sin + y * cos;
        [x * cos - y * sin, z * lift + back * tilt, z * tilt - back * lift]
    };
    let mut reach = [1f32; 2];
    for i in 0..8 {
        let v = see(s[(i & 1) * 3], s[1 + (i >> 1 & 1) * 3], s[2 + (i >> 2) * 3]);
        reach = [reach[0].max(v[0].abs()), reach[1].max(v[1].abs())];
    }
    let k = (w as f32 / 2.0 / reach[0]).min(h as f32 / 2.0 / reach[1]) * 0.92;
    let (mut px, mut deep) = (vec![0u8; w * h], vec![f32::MIN; w * h]);
    for l in &p.layers {
        let tall = ((l.height * lift * k).ceil() as i32).max(1);
        for t in &p.lines[l.from..l.to] {
            let (a, b) = (see(t.a[0], t.a[1], l.z), see(t.b[0], t.b[1], l.z));
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let n = (dx.abs().max(dy.abs()) * k).ceil().max(1.0);
            let wide = ((t.width * k * 0.5) as i32).max(0);
            // Light from the left: lines seen end-on are darker. 16 shades each for part and support.
            let len = (t.b[0] - t.a[0]).hypot(t.b[1] - t.a[1]).max(1e-6);
            let light = ((t.b[0] - t.a[0]) / len * cos - (t.b[1] - t.a[1]) / len * sin).abs();
            let shade = 1 + (light * 13.0) as u8 + 16 * if t.support { SUPPORT } else { PART };
            for i in 0..=n as i32 {
                let f = i as f32 / n;
                let (x, y) = ((w as f32 / 2.0 + (a[0] + dx * f) * k) as i32, (h as f32 / 2.0 - (a[1] + dy * f) * k) as i32);
                let d = a[2] + (b[2] - a[2]) * f;
                for yy in y - wide..=y + tall {
                    for xx in x - wide..=x + wide {
                        if xx < 0 || yy < 0 || xx >= w as i32 || yy >= h as i32 {
                            continue;
                        }
                        let at = yy as usize * w + xx as usize;
                        if d > deep[at] {
                            deep[at] = d;
                            px[at] = if yy > y { shade.saturating_sub(4).max(shade & 16 | 1) } else { shade };
                        }
                    }
                }
            }
        }
    }
    for f in &r.findings {
        let v = see(f.at[0], f.at[1], f.z);
        let (x, y) = (w as f32 / 2.0 + v[0] * k, h as f32 / 2.0 - v[1] * k);
        let c = if f.level == Level::Failure { 33 } else { 34 };
        for i in 0..720 {
            let (s, c0) = (i as f32 / 720.0 * std::f32::consts::TAU).sin_cos();
            for r in [13.0, 13.7, 14.4, 15.1, 15.8] {
                let (x, y) = ((x + c0 * r) as i32, (y + s * r) as i32);
                if x >= 0 && y >= 0 && x < w as i32 && y < h as i32 {
                    px[y as usize * w + x as usize] = c;
                }
            }
        }
    }
    let mut pal = vec![[250, 250, 248]];
    for base in [[74, 128, 178], [176, 170, 156]] {
        for i in 0..16 {
            let f = 0.55 + i as f32 / 15.0 * 0.6;
            pal.push(base.map(|c: i32| (c as f32 * f).min(255.0) as u8));
        }
    }
    pal.extend([[214, 40, 40], [232, 140, 20]]);
    png::write(w, h, &px, &pal)
}

#[cfg(test)]
mod tests {
    use super::pack;
    use crate::Report;
    use crate::gcode::{Layer, Line, Print};

    #[test]
    fn packed_line_keeps_little_endian_coordinates_and_support_bit() {
        let print = Print {
            lines: vec![Line { a: [10.0, 23.0], b: [22.0, 24.0], width: 0.5, support: true }],
            layers: vec![Layer { z: 2.5, from: 0, to: 1, ..Layer::default() }],
            ..Print::default()
        };
        let report = Report { findings: vec![], size: [8.0, 20.0, 0.0, 22.0, 24.0, 2.5], volume: 0.0, bodies: 1 };
        assert_eq!(pack(&print, &report), [100, 0, 150, 0, 188, 2, 200, 0, 125, 0, 51, 0]);
    }
}
