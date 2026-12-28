//! Models with named parts, printers, fits, and sliced files against their model.

use willitprint::gcode::Print;
use willitprint::json::Json;
use willitprint::model::{Part, Tri, V, load_parts, to_stl};
use willitprint::{Checked, Clearance, Fit, Job, Limits, job, near, printer};

fn block(at: V, size: V) -> Vec<Tri> {
    let p = |i: usize| std::array::from_fn(|k| at[k] + if i >> k & 1 == 1 { size[k] } else { 0.0 });
    [[0, 2, 3], [0, 3, 1], [4, 5, 7], [4, 7, 6], [0, 1, 5], [0, 5, 4], [2, 6, 7], [2, 7, 3], [0, 4, 6], [0, 6, 2], [1, 3, 7], [1, 7, 5]].map(|t| t.map(p)).to_vec()
}

/// A zip that is not packed.
fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let (mut o, mut dir) = (vec![], vec![]);
    for (name, d) in files {
        let at = o.len() as u32;
        let n = (d.len() as u32).to_le_bytes();
        let tail = [&[0u8; 12][..], &n, &n, &(name.len() as u16).to_le_bytes(), &[0, 0]].concat();
        o.extend([&b"PK\x03\x04\x14\0"[..], &tail, name.as_bytes(), d].concat());
        dir.extend([&b"PK\x01\x02\x14\0\x14\0"[..], &tail, &[0; 10], &at.to_le_bytes(), name.as_bytes()].concat());
    }
    let n = (files.len() as u16).to_le_bytes();
    let end = [&b"PK\x05\x06\0\0\0\0"[..], &n, &n, &(dir.len() as u32).to_le_bytes(), &(o.len() as u32).to_le_bytes(), &[0, 0]].concat();
    [o, dir, end].concat()
}

fn xml(id: usize, name: &str, t: &[Tri]) -> String {
    let v: String = t.iter().flatten().map(|v| format!("<vertex x=\"{}\" y=\"{}\" z=\"{}\"/>", v[0], v[1], v[2])).collect();
    let f: String = (0..t.len()).map(|i| format!("<triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"/>", i * 3, i * 3 + 1, i * 3 + 2)).collect();
    format!("<object id=\"{id}\" type=\"model\" name=\"{name}\"><mesh><vertices>{v}</vertices><triangles>{f}</triangles></mesh></object>")
}

fn three_mf(parts: &[(&str, Vec<Tri>)]) -> Vec<u8> {
    let o: String = parts.iter().enumerate().map(|(i, p)| xml(i + 1, p.0, &p.1)).collect();
    let b: String = (1..=parts.len()).map(|i| format!("<item objectid=\"{i}\"/>")).collect();
    zip(&[("3D/3dmodel.model", format!("<model unit=\"millimeter\"><resources>{o}</resources><build>{b}</build></model>").as_bytes())])
}

fn glb(json: &str, bin: &[u8]) -> Vec<u8> {
    let mut j = json.as_bytes().to_vec();
    j.resize(j.len().next_multiple_of(4), b' ');
    let n = |v: usize| (v as u32).to_le_bytes();
    [&b"glTF"[..], &n(2), &n(28 + j.len() + bin.len()), &n(j.len()), b"JSON", &j, &n(bin.len()), b"BIN\0", bin].concat()
}

/// One box of 1 cm, in metres with y up, used by two nodes.
fn two_nodes(second: &str) -> Vec<u8> {
    let bin: Vec<u8> = block([0.0; 3], [0.01, 0.02, 0.03]).iter().flatten().flatten().flat_map(|c| c.to_le_bytes()).collect();
    let json = format!(
        r#"{{"asset":{{"version":"2.0"}},"scenes":[{{"nodes":[0]}}],"nodes":[{{"name":"Frame","mesh":0,"children":[1]}},{{"name":"Arm",{second}"mesh":0}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":36,"type":"VEC3"}}],"bufferViews":[{{"buffer":0,"byteLength":{0}}}],"buffers":[{{"byteLength":{0}}}]}}"#,
        bin.len()
    );
    glb(&json, &bin)
}

fn go(d: &[u8], job: &Job) -> Result<Checked, String> {
    job::run(d, |p: &mut Print| Ok(Limits::of(&p.material)), job)
}
fn asked(d: &[u8], wish: &str) -> Checked {
    go(d, &Job::read(&Json::parse(wish).unwrap()).unwrap()).unwrap()
}
fn codes(c: &Checked) -> Vec<&'static str> {
    c.report.findings.iter().map(|f| f.code).collect()
}

/// A box without a lid: 40 x 30 x 20 mm, walls of 2 mm.
fn tray() -> Vec<Tri> {
    let q = |x: f32, y: f32, z: f32| [[x, y, z], [40.0 - x, y, z], [40.0 - x, 30.0 - y, z], [x, 30.0 - y, z]];
    let rings = [q(0.0, 0.0, 0.0), q(0.0, 0.0, 20.0), q(2.0, 2.0, 20.0), q(2.0, 2.0, 2.0)];
    let mut t = vec![[rings[0][0], rings[0][2], rings[0][1]], [rings[0][0], rings[0][3], rings[0][2]], [rings[3][0], rings[3][1], rings[3][2]], [rings[3][0], rings[3][2], rings[3][3]]];
    for w in rings.windows(2) {
        for k in 0..4 {
            let j = (k + 1) % 4;
            t.extend([[w[0][k], w[0][j], w[1][j]], [w[0][k], w[1][j], w[1][k]]]);
        }
    }
    t
}
fn lid(gap: f32) -> Vec<Tri> {
    block([2.0 + gap, 2.0 + gap, 12.0], [36.0 - 2.0 * gap, 26.0 - 2.0 * gap, 10.0])
}

#[test]
fn every_format_keeps_its_names() {
    let names = |d: &[u8]| load_parts(d).unwrap().into_iter().map(|p| p.name).collect::<Vec<_>>();
    let (a, b) = (block([0.0; 3], [10.0; 3]), block([20.0, 0.0, 0.0], [5.0; 3]));
    assert_eq!(names(&three_mf(&[("Box &amp; base", a.clone()), ("Lid", b)])), ["Box & base", "Lid"]);
    assert_eq!(names(b"o Left arm\nv 0 0 0\nv 9 0 0\nv 0 9 0\nv 0 0 9\ng inner\nf 1 3 2\nf 1 2 4\no Right\nf 2 3 4\nf 1 4 3\n"), ["Left arm", "Right"]);
    assert_eq!(names(b"g one\nv 0 0 0\nv 9 0 0\nv 0 9 0\nv 0 0 9\nf 1 3 2\nf 1 2 4\ng two\nf 2 3 4\nf 1 4 3\n"), ["one", "two"]);
    assert_eq!(names(&to_stl(&a)), [""]);
    // Bambu Studio and OrcaSlicer keep the names of an object and its parts in another file.
    let model = format!("<model><resources>{}{}<object id=\"3\"><components><component objectid=\"1\"/><component objectid=\"2\" transform=\"1 0 0 0 1 0 0 0 1 30 0 0\"/></components></object></resources><build><item objectid=\"3\"/></build></model>", xml(1, "", &a), xml(2, "", &a));
    let set = r#"<config><object id="3"><metadata key="name" value="Clock"/><part id="1" subtype="normal_part"><metadata key="name" value="Hand"/></part><part id="2"><metadata key="name" value="Face"/></part></object></config>"#;
    let d = zip(&[("3D/3dmodel.model", model.as_bytes()), ("Metadata/model_settings.config", set.as_bytes())]);
    assert_eq!(names(&d), ["Hand", "Face"]);
    assert_eq!(names(&zip(&[("3D/3dmodel.model", model.as_bytes())])), ["", ""]);
}

#[test]
fn glb_is_read_in_metres_with_y_up() {
    let p = load_parts(&two_nodes(r#""translation":[0.05,0,0],"#)).unwrap();
    assert_eq!(p.iter().map(|p| &*p.name).collect::<Vec<_>>(), ["Frame", "Arm"]);
    let [a, b] = willitprint::model::bounds(&p[1].tris);
    for (k, (lo, hi)) in [(50.0, 60.0), (-30.0, 0.0), (0.0, 20.0)].into_iter().enumerate() {
        assert!((a[k] - lo).abs() < 1e-3 && (b[k] - hi).abs() < 1e-3, "{a:?} {b:?}");
    }
    // A mirrored copy is still right side out.
    let p = load_parts(&two_nodes(r#""scale":[-1,1,1],"translation":[0.05,0,0],"#)).unwrap();
    assert!(near::skin(&p[1].tris).turned.is_none());
    let c = go(&two_nodes(r#""scale":[-1,1,1],"translation":[0.05,0,0],"#), &Job::default()).unwrap();
    assert!((c.report.volume - 12_000.0).abs() < 200.0 && c.report.verdict() == "ok", "{:?}", codes(&c));
    let e = load_parts(br#"{"asset":{"version":"2.0"},"buffers":[{"uri":"a.bin"}]}"#).unwrap_err();
    assert!(e.contains("GLB"), "{e}");
}

#[test]
fn findings_name_their_part_and_parts_can_be_checked_alone() {
    let d = three_mf(&[("Foot", block([0.0; 3], [20.0, 20.0, 5.0])), ("Bolt", block([5.0, 5.0, 12.0], [8.0, 8.0, 20.0])), ("Bolt", block([30.0, 5.0, 12.0], [8.0, 8.0, 20.0]))]);
    let c = go(&d, &Job::default()).unwrap();
    assert!(c.report.verdict() == "fail" && c.report.findings.iter().all(|f| f.part.as_deref() == Some("Bolt")), "{:?}", c.report.findings);
    assert_eq!(c.parts.iter().map(|p| (&*p.name, p.verdict)).collect::<Vec<_>>(), [("Foot", "ok"), ("Bolt", "fail"), ("Bolt", "fail")]);
    let c = asked(&d, r#"{"each":true,"printer":"a1"}"#);
    assert_eq!(c.report.verdict(), "ok", "{:?}", c.report.findings);
    assert_eq!(c.parts.iter().map(|p| (&*p.name, p.count)).collect::<Vec<_>>(), [("Foot", 1), ("Bolt", 2)]);
    let j = Json::parse(&c.to_json()).unwrap();
    assert_eq!(j.get("model_parts").list()[1].get("name").str(), Some("Bolt"));
}

#[test]
fn fits_are_measured() {
    for (gap, code, verdict) in [(0.2f32, None, "ok"), (0.1, Some("tight-fit"), "tight"), (0.5, Some("loose-fit"), "loose"), (-0.3, Some("overlap"), "overlap")] {
        let d = three_mf(&[("Box", tray()), ("Lid", lid(gap))]);
        for each in [false, true] {
            let c = go(&d, &Job { each, fits: vec![Fit::read("lid, box=slide").unwrap()], ..Default::default() }).unwrap();
            assert_eq!(c.fits.len(), 1);
            assert_eq!(c.fits[0].verdict, verdict, "{gap}: {:?}", c.fits);
            if gap > 0.0 {
                assert!((c.fits[0].gap.unwrap() - gap).abs() < 0.01, "{:?}", c.fits);
            } else {
                assert!((0.25..0.6).contains(&c.fits[0].overlap), "{:?}", c.fits);
            }
            assert_eq!(codes(&c).into_iter().find(|c| ["tight-fit", "loose-fit", "overlap"].contains(c)), code);
        }
    }
    // The printer's own clearance changes what is tight.
    let d = three_mf(&[("Box", tray()), ("Lid", lid(0.1))]);
    assert_eq!(asked(&d, r#"{"fits":["Lid,Box=slide"],"clearance_mm":{"slide":0.12}}"#).fits[0].verdict, "ok");
    // Parts that only lie on each other fit a press, and others far away cannot be measured.
    let d = three_mf(&[("A", block([0.0; 3], [10.0; 3])), ("B", block([50.0, 0.0, 0.0], [10.0; 3]))]);
    let c = asked(&d, r#"{"fits":["A,B=press"]}"#);
    assert_eq!((codes(&c), c.fits[0].verdict), (vec!["no-fit"], "unmeasured"));
    let e = go(&d, &Job { fits: vec![Fit::read("A,C=press").unwrap()], ..Default::default() }).err().unwrap();
    assert!(e.contains('C') && e.contains("A, B"), "{e}");
    for bad in ["A=slide", "A,B", "A,B=glue"] {
        assert!(Fit::read(bad).is_err());
    }
}

#[test]
fn clearances_are_read_as_print3d_keeps_them() {
    let c = Clearance::read(r#"{"clearance_mm": {"slide": 0.16, "free": 0.3}, "calibrated_at": "2026-01-01"}"#).unwrap();
    assert_eq!(c.0, [0.05, 0.10, 0.16, 0.3]);
    assert_eq!(Clearance::read("slide=0.16, free=0.3").unwrap(), c);
    for bad in ["slide", "slide=x", "slide=9", "glue=0.1", "slide=0.01", "{", "{\"slide\":\"a\"}"] {
        assert!(Clearance::read(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_printer_has_limits() {
    assert!(printer::known().iter().all(|p| printer::find(&p.key).unwrap() == *p));
    assert!(printer::find("a2").is_err() && printer::find(r#"{"bed_mm":[1]}"#).is_err());
    let own = printer::find(r#"{"name":"Mine","bed_mm":[100,100,50],"nozzle_mm":0.6}"#).unwrap();
    assert_eq!((own.bed, own.nozzle), ([100.0, 100.0, 50.0], 0.6));
    let beam = |x: f32, z: f32| to_stl(&block([0.0; 3], [x, 10.0, z]));
    let big = |d: &[u8]| codes(&asked(d, r#"{"printer":"mk"}"#.replace("mk", "prusa-mini").as_str())).contains(&"too-big");
    // 240 mm goes across a plate of 180 mm, 260 mm does not.
    assert!(!big(&beam(170.0, 10.0)) && !big(&beam(240.0, 10.0)) && big(&beam(260.0, 10.0)) && big(&beam(20.0, 190.0)));
}

/// Boxes, sliced: x, y, z, and their sizes.
fn sliced(boxes: &[[f32; 6]], head: &str) -> Vec<u8> {
    let mut o = format!(";Generated with Cura_SteamEngine 5.4.0\nM104 S200\nM83\n{head}");
    let top = boxes.iter().map(|b| b[5]).fold(0.0, f32::max);
    for i in 0..(top / 0.2).round() as usize {
        let z = (i + 1) as f32 * 0.2;
        o += &format!(";LAYER:{i}\nG0 Z{z:.2}\n;TYPE:WALL-OUTER\n");
        for b in boxes.iter().filter(|b| z < b[5] + 0.01) {
            let mut y = b[1] + 0.2;
            while y < b[1] + b[4] {
                o += &format!(
                    "G10\nG0 X{:.2} Y{y:.2} F9000\nG1 X{:.2} E{:.4} F1800\n",
                    b[0] + 0.2,
                    b[0] + b[3] - 0.2,
                    (b[3] - 0.4) * 0.2 * 0.42 / 2.405
                );
                y += 0.4;
            }
        }
    }
    o.into_bytes()
}

#[test]
fn a_sliced_file_is_held_against_its_printer() {
    let mini = |d: &[u8]| codes(&asked(d, r#"{"printer":"prusa-mini"}"#));
    let ok = [50.0, 50.0, 0.0, 30.0, 30.0, 10.0];
    assert_eq!(mini(&sliced(&[ok], "")), [""; 0]);
    assert_eq!(mini(&sliced(&[ok], "; nozzle_diameter = 0.6\n")), ["wrong-printer"]);
    assert_eq!(mini(&sliced(&[ok], "; bed_shape = 0x0,250x0,250x210,0x210\n")), ["wrong-printer"]);
    assert_eq!(mini(&sliced(&[[160.0, 50.0, 0.0, 30.0, 30.0, 10.0]], "")), ["off-plate"], "the file names no plate, the printer does");
    assert!(mini(&sliced(&[[50.0, 50.0, 0.0, 60.0, 60.0, 181.0]], "")).contains(&"too-tall"));
    let d = sliced(&[[5.0, 5.0, 0.0, 30.0, 30.0, 10.0]], "");
    assert!(codes(&asked(&d, r#"{"printer":"x1c"}"#)).contains(&"blocked-corner"));
    assert_eq!(codes(&asked(&d, r#"{"printer":"a1"}"#)), [""; 0]);
}

#[test]
fn a_sliced_file_is_held_against_its_model() {
    let against = |d: &[u8], m: &[Vec<Tri>]| codes(&go(d, &Job { against: Some(&to_stl(&m.concat())), ..Default::default() }).unwrap());
    let part = block([0.0; 3], [30.0, 20.0, 10.0]);
    let one = [50.0, 50.0, 0.0, 30.0, 20.0, 10.0];
    assert_eq!(against(&sliced(&[one], ""), std::slice::from_ref(&part)), [""; 0]);
    assert_eq!(against(&sliced(&[[50.0, 50.0, 0.0, 20.0, 30.0, 10.0]], ""), std::slice::from_ref(&part)), [""; 0], "turned a quarter on the plate");
    assert_eq!(against(&sliced(&[[50.0, 50.0, 0.0, 33.0, 22.0, 10.0]], ""), std::slice::from_ref(&part)), ["not-the-model"]);
    assert_eq!(against(&sliced(&[[50.0, 50.0, 0.0, 30.0, 20.0, 8.0]], ""), std::slice::from_ref(&part)), ["not-the-model"]);
    let two = [part.clone(), block([40.0, 0.0, 0.0], [30.0, 20.0, 10.0])];
    assert_eq!(against(&sliced(&[one, [50.0, 100.0, 0.0, 30.0, 20.0, 10.0]], ""), &two), [""; 0], "moved on the plate");
    assert_eq!(against(&sliced(&[one], ""), &two), ["missing-part"]);
    // The question makes no sense the other way around.
    assert!(go(&to_stl(&part), &Job { against: Some(&to_stl(&part)), ..Default::default() }).is_err());
    assert!(go(&sliced(&[one], ""), &Job { each: true, ..Default::default() }).is_err());
}

#[test]
fn the_surface_is_described() {
    let s = near::skin(&block([0.0; 3], [10.0; 3]));
    assert_eq!((s.triangles, s.pieces, s.holes, s.open, s.shared), (12, 1, Some(0), 0, 0));
    assert!((s.area - 600.0).abs() < 0.01);
    let coupon = printer::coupon();
    for Part { name, tris } in &coupon {
        let s = near::skin(tris);
        assert_eq!((s.pieces, s.holes, s.open), (1, Some((name != "Pin") as usize), 0), "{name}");
    }
    assert_eq!(near::skin(&block([0.0; 3], [10.0; 3])[1..]).open, 3);
    // An inside-out box is a hollow in a larger one, and a mistake next to it.
    let flip = |t: Vec<Tri>| t.into_iter().map(|[a, b, c]| [a, c, b]).collect::<Vec<_>>();
    let big = block([0.0; 3], [30.0; 3]);
    assert!(near::skin(&[big.clone(), flip(block([10.0; 3], [5.0; 3]))].concat()).turned.is_none());
    let c = go(&to_stl(&[big, flip(block([40.0, 0.0, 0.0], [5.0; 3]))].concat()), &Job::default()).unwrap();
    assert!(codes(&c).contains(&"inside-out"), "{:?}", codes(&c));
}

#[test]
fn the_coupon_prints_and_has_the_gaps_it_says() {
    let parts = printer::coupon();
    let tris: Vec<Tri> = parts.iter().flat_map(|p| p.tris.iter().copied()).collect();
    let c = go(&to_stl(&tris), &Job::default()).unwrap();
    assert_eq!((c.report.verdict(), c.report.bodies), ("ok", 9), "{:?}", c.report.findings);
    let pin = parts.iter().find(|p| p.name == "Pin").unwrap();
    for (ring, gap) in [("Ring 0.05", 0.05), ("Ring 0.40", 0.40)] {
        let ring = parts.iter().find(|p| p.name == ring).unwrap();
        let mid = |p: &Part| { let [a, b] = willitprint::model::bounds(&p.tris); [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0] };
        let (r, p) = (mid(ring), mid(pin));
        // Put the ring around the pin, above its foot.
        let moved = Part { name: String::new(), tris: ring.tris.iter().map(|t| t.map(|v| [v[0] - r[0] + p[0], v[1] - r[1] + p[1], v[2] + 10.0])).collect() };
        let m = near::pair(&near::Body::new(&moved), &near::Body::new(pin));
        assert!((m.gap.unwrap() - gap).abs() < 0.04, "{gap}: {m:?}");
    }
}

#[test]
fn every_part_is_saved_the_best_way_up() {
    // A mushroom, twice, and a plate with an odd name.
    let mushroom = |x: f32| [block([x + 8.0, 8.0, 0.0], [4.0, 4.0, 10.0]), block([x, 0.0, 10.0], [20.0, 20.0, 3.0])].concat();
    let model = three_mf(&[("Knob", mushroom(0.0)), ("Knob", mushroom(40.0)), ("../a b:c", block([0.0, 50.0, 7.0], [30.0, 20.0, 3.0]))]);
    let c = job::run(&model, |_| Ok(Limits::of("")), &Job { each: true, ..Default::default() }).unwrap();
    let l = c.turned_parts();
    assert_eq!(l.iter().map(|p| (p.0.as_str(), p.1)).collect::<Vec<_>>(), [("Knob.stl", 2), ("___a_b_c.stl", 1)]);
    for (_, _, stl) in &l {
        let again = willitprint::check_file(stl, |_| Ok(Limits::of(""))).unwrap();
        assert!(again.report.verdict() != "fail");
        assert!(willitprint::model::bounds(&again.tris)[0].iter().all(|v| v.abs() < 1e-3));
    }
}
