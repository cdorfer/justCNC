use justcnc::{P3, gcode, grid::Grid, mesh::Mesh, player::Player, ops::{self, Kind, Path, Side, Tabs}, project::*, sim, tool::*, vcarve, vector, view::Camera};

fn tool(shape: Shape, d: f64) -> Tool {
    Tool { name: "t".into(), number: 1, shape, diameter: d, feed: 1000.0, plunge: 500.0, rpm: 20000.0, stepover: d * 0.4, stepdown: 3.0, own: Default::default() }
}

/// A closed bumpy block, w x w, `n` cells a side.
fn relief(w: f64, n: usize, f: impl Fn(f64, f64) -> f64) -> Mesh {
    let v = |i: usize, j: usize| {
        let (x, y) = (w * i as f64 / n as f64, w * j as f64 / n as f64);
        [x as f32, y as f32, f(x, y) as f32]
    };
    let mut tris = vec![];
    for j in 0..n {
        for i in 0..n {
            tris.push([v(i, j), v(i + 1, j), v(i + 1, j + 1)]);
            tris.push([v(i, j), v(i + 1, j + 1), v(i, j + 1)]);
        }
    }
    Mesh { tris }
}

fn mountain(x: f64, y: f64) -> f64 {
    let g = |cx: f64, cy: f64, s: f64, h: f64| h * (-((x - cx).powi(2) + (y - cy).powi(2)) / (s * s)).exp();
    g(25.0, 28.0, 11.0, 14.0) + g(40.0, 15.0, 7.0, 8.0) + 0.6 * (x * 0.9).sin() * (y * 0.7).cos()
}

#[test]
fn ball_touches_sphere_at_the_exact_height() {
    let r = 8.0f64;
    let m = relief(30.0, 300, |x, y| (r * r - (x - 15.0).powi(2) - (y - 15.0).powi(2)).max(0.0).sqrt());
    let mut g = Grid::new(0.0, 0.0, 30.0, 30.0, 0.05, -5.0);
    g.draw_mesh(&m);
    let tip = g.tip_map(&tool(Shape::Ball, 3.0));
    for (dx, dy) in [(0.0, 0.0), (2.0, 1.0), (3.5, -2.0), (-4.0, 3.0), (0.03, 5.02)] {
        let want = ((r + 1.5f64).powi(2) - dx * dx - dy * dy).sqrt() - 1.5;
        let got = tip.sample(15.0 + dx, 15.0 + dy);
        assert!((got - want).abs() < 0.02, "at {dx},{dy}: {got} instead of {want}");
    }
}

#[test]
fn taper_profile_is_continuous() {
    let t = tool(Shape::TaperedBall { tip_radius: 0.5, half_angle: 5.0 }, 6.0);
    let mut last = 0.0;
    for k in 0..=3000 {
        let z = t.profile(k as f64 * 0.001);
        assert!(z >= last - 1e-9 && z - last < 0.05);
        last = z;
    }
}

#[test]
fn stl_binary_ascii_and_damaged() {
    let m = relief(10.0, 4, |x, _| x);
    let mut b = m.to_stl();
    b[..5].copy_from_slice(b"solid"); // binary files with this header are common
    assert_eq!(Mesh::parse(&b).unwrap().tris, m.tris);
    let a = b"solid a\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1e0 0\nendloop\nendfacet\nendsolid";
    assert_eq!(Mesh::parse(a).unwrap().tris.len(), 1);
    b.truncate(200);
    assert!(Mesh::parse(&b).is_err());
    assert!(Mesh::parse(b"").is_err());
}

fn project(w: f64, thick: f64) -> Project {
    let mut p = Project::default();
    p.stock = Stock { width: w, height: w, thickness: thick, ..Default::default() };
    p
}

fn op(kind: OpKind, tool: Tool) -> Op {
    Op::new("op", Face::Front, tool, kind)
}

#[test]
fn relief_job_has_no_gouges_and_clean_finish() {
    let p = project(50.0, 25.0);
    let raw = relief(50.0, 400, mountain);
    let model = Model { path: String::new(), turns: vec![], width: 50.0, height_z: 0.0, top_gap: 0.5, center: [25.0, 25.0] };
    let m = model.place(&raw);
    for angle in [0.0, 90.0, 37.0] {
        let surf = p.surface(&m, 0.05);
        let mut stock = p.blank(0.05, 0.0);
        let mut em = tool(Shape::Flat, 6.0);
        em.stepdown = 6.0;
        let r = p.calculate(&op(OpKind::Rough { angle, allowance: 0.5 }, em.clone()), Some(&m)).unwrap();
        sim::carve(&mut stock, &r.path, &em);
        let (g, _) = sim::compare(&stock, &surf);
        assert!(g < 0.001, "roughing gouges by {g} at {angle}");
        let mut bn = tool(Shape::Ball, 2.0);
        bn.stepover = 0.2;
        let f = p.calculate(&op(OpKind::Finish { angle, overrun: 0.6 }, bn.clone()), Some(&m)).unwrap();
        sim::carve(&mut stock, &f.path, &bn);
        let (g, left) = sim::compare(&stock, &surf);
        println!("angle {angle}: gouge {g:.4} left {left:.4}");
        assert!(g < 0.02, "finishing gouges by {g} at {angle}");
        assert!(left < 0.06, "finishing leaves {left} at {angle}");
        assert_safe(&f.path);
        assert_safe(&r.path);
    }
}

/// Fast moves go sideways only at the safe height. That going down fast never touches
/// material is checked by simulation in `fast_moves_stay_clear_of_material`.
fn assert_safe(p: &Path) {
    let mut at: P3 = [0.0, 0.0, p.safe];
    for m in &p.moves {
        if m.kind == Kind::Rapid {
            let sideways = m.p[0] != at[0] || m.p[1] != at[1];
            assert!(!sideways || (m.p[2] >= p.safe && at[2] >= p.safe), "rapid through the blank: {at:?} to {:?}", m.p);
        }
        if m.kind == Kind::Plunge {
            assert!(m.p[0] == at[0] && m.p[1] == at[1]);
        }
        at = m.p;
    }
    assert!(at[2] >= p.safe);
}

/// Simulates and returns (stray cuts outside the shape, share of the shape at full depth).
fn pocket_quality(r: &[vector::Region], path: &Path, t: &Tool, depth: f64) -> (usize, f64) {
    let mut g = Grid::new(0.0, 0.0, 60.0, 60.0, 0.1, 0.0);
    sim::carve(&mut g, path, t);
    let grown = vector::offset(r, 0.12);
    let (mut stray, mut all, mut done) = (0, 0, 0);
    for j in 0..g.ny {
        for i in 0..g.nx {
            let q = [i as f64 * 0.1, j as f64 * 0.1];
            if !vector::contains(&grown, q) {
                stray += usize::from(g.at(i, j) < -0.001);
            } else if vector::contains(r, q) {
                all += 1;
                done += usize::from((g.at(i, j) as f64 + depth).abs() < 0.01);
            }
        }
    }
    (stray, done as f64 / all as f64)
}

#[test]
fn pocket_with_island() {
    let r = vector::clean(&[vector::rect(10.0, 10.0, 40.0, 30.0)[0].clone(), vector::circle(28.0, 24.0, 6.0)[0].clone()], true);
    assert_eq!((r.len(), r[0].len()), (1, 2));
    for step in [1.2, 2.9] {
        let mut t = tool(Shape::Flat, 3.0);
        t.stepover = step;
        let p = ops::pocket(&r, &t, 0.0, 5.0, &Default::default(), 5.0).unwrap();
        let (stray, done) = pocket_quality(&r, &p, &t, 5.0);
        println!("pocket step {step}: stray {stray}, cleared {done:.4}");
        assert_eq!(stray, 0);
        assert!(done > 0.985, "{done}");
        assert_safe(&p);
    }
    assert!(ops::pocket(&r, &tool(Shape::Flat, 40.0), 0.0, 5.0, &Default::default(), 5.0).is_err());
}

#[test]
fn cutout_keeps_part_and_tabs() {
    let r = vec![vector::rect(15.0, 15.0, 30.0, 30.0)];
    let t = tool(Shape::Flat, 3.0);
    let p = ops::profile(&r, &t, Side::Outside, 0.0, 10.0, Tabs { count: 4, width: 5.0, height: 2.0 }, &Default::default(), 5.0).unwrap();
    assert_safe(&p);
    let mut g = Grid::new(0.0, 0.0, 60.0, 60.0, 0.1, 0.0);
    sim::carve(&mut g, &p, &t);
    let (mut full, mut tab) = (0, 0);
    for k in 0..1200 {
        // Walk once around the middle of the slot.
        let (s, d) = (k / 300, (k % 300) as f64 * 0.11);
        let q = [[13.5 + d, 13.5], [46.5, 13.5 + d], [46.5 - d, 46.5], [13.5, 46.5 - d]][s];
        let z = g.sample(q[0], q[1]);
        if (z + 10.0).abs() < 0.02 { full += 1 } else if (z + 8.0).abs() < 0.02 { tab += 1 }
    }
    println!("slot: {full} full, {tab} tab of 1200");
    assert!(full > 850 && (120..260).contains(&tab));
    for (i, j) in [(153, 153), (300, 153), (447, 447), (300, 300)] {
        assert_eq!(g.at(i, j), 0.0, "the part was cut at {i},{j}");
    }
}

#[test]
fn vcarve_fills_shapes_and_stays_inside() {
    // A 10 x 4 bar: the ridge runs at depth 2 with a 90 degree bit and climbs into all four corners.
    let bar = vec![vector::rect(20.0, 20.0, 10.0, 4.0)];
    let w = vcarve::medial_walks(&bar).unwrap();
    assert_eq!(w.len(), 1);
    let near = |x: f64, y: f64, r: f64| w[0].iter().any(|q| (q[0] - x).hypot(q[1] - y) < 0.01 && (q[2] - r).abs() < 0.01);
    assert!(near(20.0, 20.0, 0.0) && near(30.0, 24.0, 0.0) && near(22.0, 22.0, 2.0) && near(28.0, 22.0, 2.0));

    let a = Art { name: "a".into(), face: Face::Front, source: Source::Text { text: "Säntis\n2502 m".into(), font: "DejaVu Serif".into(), cap: 8.0 }, center: [30.0, 30.0], angle: 0.0 };
    let r = a.regions().unwrap();
    for (angle, max) in [(90.0, 3.0), (60.0, 5.0), (90.0, 0.4)] {
        let mut t = tool(Shape::V { angle }, 6.0);
        t.stepover = 0.2;
        let k = (angle.to_radians() / 2.0f64).tan();
        let start = 0.0;
        let p = ops::vcarve(&r, &t, start, max, 5.0).unwrap();
        assert_safe(&p);
        let mut g = Grid::new(0.0, 0.0, 60.0, 60.0, 0.05, 0.0);
        sim::carve(&mut g, &p, &t);
        let grown = vector::offset(&r, 0.06);
        let core = vector::offset(&r, -0.15);
        let (mut stray, mut all, mut open) = (0, 0, 0);
        for j in (0..g.ny).step_by(2) {
            for i in (0..g.nx).step_by(2) {
                let q = [i as f64 * 0.05, j as f64 * 0.05];
                if g.at(i, j) < -0.01 && !vector::contains(&grown, q) {
                    stray += 1;
                }
                if vector::contains(&core, q) {
                    all += 1;
                    open += usize::from((g.at(i, j) as f64) < -(0.10 / k).min(max * 0.8));
                }
            }
        }
        println!("text V{angle} max {max}: stray {stray}, carved {open}/{all}, deepest {:.2}", p.moves.iter().map(|m| m.p[2]).fold(0.0, f64::min));
        assert_eq!(stray, 0);
        assert!(open as f64 > all as f64 * 0.985);
    }
}

#[test]
fn svg_shapes_have_real_size() {
    let r = vector::svg(br#"<svg xmlns="http://www.w3.org/2000/svg" width="96" height="192"><path fill-rule="evenodd" d="M0 0H96V96H0Z M24 24H72V72H24Z"/></svg>"#).unwrap();
    let (lo, hi) = vector::bounds(&r).unwrap();
    assert!((lo[0]).abs() < 0.01 && (hi[0] - 25.4).abs() < 0.01 && (lo[1] - 25.4).abs() < 0.01 && (hi[1] - 50.8).abs() < 0.01);
    assert!(vector::contains(&r, [2.0, 30.0]) && !vector::contains(&r, [12.7, 38.1]));
}

#[test]
fn gcode_round_trip_in_every_dialect() {
    let t = &default_tools()[1];
    let p = ops::pocket(&[vector::rect(5.0, 5.0, 20.0, 20.0)], t, 0.0, 4.0, &Default::default(), 5.0).unwrap();
    for post in gcode::posts() {
        let s = gcode::write(&p, t, "Tasche (groß) ü", &["Block 10 x 10 (test)"], &post).unwrap();
        assert!(s.is_ascii());
        assert!(s.lines().all(|l| l.matches('(').count() == l.matches(')').count() && l.matches('(').count() <= 1));
        let q = gcode::read(s.as_bytes()).unwrap();
        let ends = |p: &Path| p.moves.iter().map(|m| m.p.map(|v| (v * 1000.0).round() as i64)).collect::<Vec<_>>();
        let (mut a, mut b) = (ends(&p), ends(&q));
        a.dedup();
        b.dedup();
        if b[0] != a[0] { b.remove(0); } // the header's own move to the safe height
        assert_eq!(a, b, "{}", post.name);
        assert!(s.contains("F800") && s.contains("F2000"));
    }
    assert!(gcode::read(b"G5 X1 Y2").is_err());
    let arc = gcode::read(b"G0 X10 Y0 Z1\nG3 X-10 Y0 I-10 J0 F100").unwrap();
    assert!(arc.moves.iter().all(|m| (m.p[0].hypot(m.p[1]) - 10.0).abs() < 1e-6) && arc.moves.iter().any(|m| m.p[1] > 9.99));
}

#[test]
fn unsafe_jobs_are_refused() {
    let mut p = project(50.0, 10.0);
    p.art.push(Art { name: "r".into(), face: Face::Back, source: Source::Rect { w: 20.0, h: 20.0 }, center: [25.0, 25.0], angle: 0.0 });
    let t = tool(Shape::Flat, 3.0);
    let k = |depth| OpKind::Pocket { art: 0, start: 0.0, depth };
    assert!(p.calculate(&op(k(5.0), t.clone()), None).is_err(), "wrong side");
    p.art[0].face = Face::Front;
    assert!(p.calculate(&op(k(5.0), t.clone()), None).is_ok());
    assert!(p.calculate(&op(k(10.5), t.clone()), None).is_err(), "through the blank");
    assert!(p.calculate(&op(k(f64::NAN), t.clone()), None).is_err());
    let mut bad = t.clone();
    bad.feed = 0.0;
    assert!(p.calculate(&op(k(5.0), bad), None).is_err());
    let back = Project::open(&p.save()).unwrap();
    assert_eq!(back, p);
}

fn reference(name: &str) -> Option<Path> {
    let d = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(name)).ok()?;
    Some(gcode::read(&d).unwrap())
}

/// Rebuilds the relief from a real finishing file, then makes the same job with our own toolpaths.
/// Skipped when the private reference files are not there.
#[test]
fn real_mountain_job() {
    let (Some(rough), Some(fin)) = (reference("2_Schruppen_6mm_26k.NC"), reference("3_Schlichten_2mm_kk_29k.NC")) else { return };
    let tools = default_tools();
    let (em, bn) = (&tools[0], &tools[2]);
    let p = project(120.0, 40.0);
    let mut target = p.blank(0.1, 0.0);
    sim::carve(&mut target, &rough, em);
    sim::carve(&mut target, &fin, bn);
    println!("reference: rough {:.1} min, finish {:.1} min", sim::minutes(&rough, em), sim::minutes(&fin, bn));

    let n = 600;
    let raw = relief(120.0, n, |x, y| target.sample(x, y));
    let top = -raw.bounds().1[2];
    let m = Model { path: String::new(), turns: vec![], width: 120.0, height_z: 0.0, top_gap: top.max(0.0), center: [60.0, 60.0] }.place(&raw);
    let surf = p.surface(&m, 0.1);
    let mut stock = p.blank(0.1, 0.0);
    let clock = std::time::Instant::now();
    let r = p.calculate(&op(OpKind::Rough { angle: 90.0, allowance: 0.5 }, em.clone()), Some(&m)).unwrap();
    let t1 = clock.elapsed();
    let f = p.calculate(&op(OpKind::Finish { angle: 90.0, overrun: 0.0 }, bn.clone()), Some(&m)).unwrap();
    let t2 = clock.elapsed() - t1;
    sim::carve(&mut stock, &r.path, em);
    let (g0, _) = sim::compare(&stock, &surf);
    sim::carve(&mut stock, &f.path, bn);
    let t3 = clock.elapsed() - t1 - t2;
    let (g, left) = sim::compare(&stock, &surf);
    println!("ours: rough {:.1} min {:.1} m, finish {:.1} min {:.1} m {} moves; calculated in {t1:?} + {t2:?}, simulated in {t3:?}", r.minutes, r.length / 1e3, f.minutes, f.length / 1e3, f.path.moves.len());
    println!("gouge: rough {g0:.4}, finish {g:.4}; left {left:.3}");
    assert!(g0 < 0.001 && g < 0.03);
    assert_safe(&r.path);
    assert_safe(&f.path);
    if let Ok(d) = std::env::var("JUSTCNC_WRITE_STL") {
        std::fs::write(d, raw.to_stl()).unwrap();
    }
}

#[test]
fn reads_all_reference_files() {
    for f in ["00_planieren_6mm_26k.NC", "01_GravurRueckseite.NC"] {
        if let Some(p) = reference(f) {
            assert!(p.moves.len() > 90 && p.safe == 20.0);
        }
    }
}

#[test]
fn zero_point_only_shifts_the_output() {
    let mut p = project(50.0, 20.0);
    p.art.push(Art { name: "r".into(), face: Face::Front, source: Source::Rect { w: 20.0, h: 20.0 }, center: [20.0, 30.0], angle: 0.0 });
    let t = tool(Shape::Flat, 3.0);
    let pocket = op(OpKind::Pocket { art: 0, start: 0.0, depth: 4.0 }, t.clone());
    let mut back = op(OpKind::Facing { depth: 1.5 }, t.clone());
    back.face = Face::Back;
    p.ops = vec![pocket.clone(), back.clone()];
    let job = p.calculate(&pocket, None).unwrap();
    for post in gcode::posts() {
        p.post = post;
        for x in 0..3u8 {
            for y in 0..3u8 {
                for z in [ZeroZ::Top, ZeroZ::Bed] {
                    p.zero[0] = Zero { anchor: [x, y], shift: [1.25, -2.0], z };
                    let s = p.gcode(&pocket, &job.path, "a").unwrap();
                    assert!(s.contains("Block 50 x 50 x 18.5 mm Softwood") && s.contains("Zero "));
                    // The back was faced by 1.5 mm, so the top sits 18.5 mm above the bed.
                    let o = [25.0 * x as f64 + 1.25, 25.0 * y as f64 - 2.0, if z == ZeroZ::Bed { -18.5 } else { 0.0 }];
                    let q = gcode::read(s.as_bytes()).unwrap();
                    assert!((q.moves[0].p[2] - (5.0 - o[2])).abs() < 1e-9, "the first move must go to the safe height");
                    assert!((q.safe - (5.0 - o[2])).abs() < 1e-9);
                    let range = |m: &Path, a: usize, cut: bool| m.moves.iter().filter(|m| !cut || m.kind != Kind::Rapid).map(|m| m.p[a]).fold((f64::MAX, f64::MIN), |r, v| (r.0.min(v), r.1.max(v)));
                    for a in 0..3 {
                        let (want, got) = (range(&job.path, a, true), range(&q, a, true));
                        assert!((want.0 - o[a] - got.0).abs() < 0.001 && (want.1 - o[a] - got.1).abs() < 0.001, "axis {a}: {want:?} {got:?} {o:?}");
                    }
                }
            }
        }
    }
    // The back starts at full thickness.
    p.zero[1].z = ZeroZ::Bed;
    let j = p.calculate(&back, None).unwrap();
    let q = gcode::read(p.gcode(&back, &j.path, "b").unwrap().as_bytes()).unwrap();
    assert!((q.moves.iter().map(|m| m.p[2]).fold(f64::MAX, f64::min) - 18.5).abs() < 1e-9);
    // Depth limits on the front follow the thinner block.
    let deep = |depth| op(OpKind::Pocket { art: 0, start: 0.0, depth }, t.clone());
    assert!(p.calculate(&deep(18.5), None).is_ok() && p.calculate(&deep(19.0), None).is_err());
}

#[test]
fn projects_from_the_first_version_still_open() {
    let mut v: serde_json::Value = serde_json::from_str(&Project::default().save()).unwrap();
    v.as_object_mut().unwrap().remove("zero");
    let o = v.as_object_mut().unwrap();
    o.remove("models");
    o.remove("flip");
    let old = serde_json::json!({"path": "a.stl", "turns": [2], "width": 90.0, "height_z": 0.0, "top_gap": 1.0, "center": [60.0, 60.0]});
    o.insert("model".into(), old);
    v["stock"].as_object_mut().unwrap().remove("material");
    let p = Project::open(&v.to_string()).unwrap();
    assert!(p.models.len() == 1 && p.models[0].width == 90.0 && p.models[0].turns == [2]);
    assert_eq!(Project { models: vec![], ..p.clone() }, Project::default());
    assert_eq!(Project::open(&p.save()).unwrap(), p);
}

#[test]
fn playback_matches_the_direct_simulation() {
    let mut p = project(50.0, 25.0);
    let model = Model { path: String::new(), turns: vec![], width: 50.0, height_z: 0.0, top_gap: 1.0, center: [25.0, 25.0] };
    let m = model.place(&relief(50.0, 200, mountain));
    let mut em = tool(Shape::Flat, 6.0);
    em.stepdown = 6.0;
    p.ops = vec![op(OpKind::Facing { depth: 1.0 }, em.clone()), op(OpKind::Rough { angle: 0.0, allowance: 0.5 }, em), op(OpKind::Finish { angle: 90.0, overrun: 0.0 }, tool(Shape::Ball, 3.0))];
    let mut direct = p.blank(0.1, 0.0);
    let mut jobs = vec![];
    for (k, o) in p.ops.iter().enumerate() {
        let j = std::sync::Arc::new(p.calculate(o, Some(&m)).unwrap());
        sim::carve(&mut direct, &j.path, &o.tool);
        jobs.push((k, format!("op {k}"), Face::Front, o.tool.clone(), j));
    }
    let minutes: f64 = jobs.iter().map(|j| j.4.minutes).sum();
    let far = |a: &Grid, b: &Grid| a.z.iter().zip(&b.z).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    let mut a = Player::new(p.blank(0.1, 0.0), jobs.clone());
    assert!((a.total / 60.0 - minutes).abs() < 1e-6);
    // Uneven steps, like real frames.
    let mut k = 0;
    while a.time() < a.total {
        k += 1;
        a.seek(a.time() + 0.05 + (k * 7919 % 100) as f64 * 0.02);
    }
    let d = far(&a.stock()[0], &direct);
    println!("{k} frames, differs by {d}");
    assert!(d < 0.03, "{d}");
    // Jumping back and forth gives the same state as going there directly.
    let t = a.total * 0.43;
    a.seek(t);
    let mut b = Player::new(p.blank(0.1, 0.0), jobs);
    b.seek(t);
    assert_eq!(a.now().at, b.now().at);
    // Halfway through roughing there are steep steps, where a node can fall just inside or
    // outside the cutter's edge. Those few may differ, but only slightly.
    let off = a.stock()[0].z.iter().zip(&b.stock()[0].z).filter(|(a, b)| (*a - *b).abs() > 0.03).count();
    assert!(off * 100 < a.stock()[0].z.len() && far(&a.stock()[0], &b.stock()[0]) < 0.3, "{off} nodes, {}", far(&a.stock()[0], &b.stock()[0]));
    // Material never grows, and the start is untouched.
    a.seek(0.0);
    assert!(a.stock()[0].z.iter().all(|z| *z == 0.0) && a.now().at == [0.0, 0.0, 5.0]);
    // Operation jumps.
    a.seek(a.next());
    assert_eq!(a.now().step, 1);
    a.seek(a.next());
    assert_eq!(a.now().step, 2);
    a.seek(a.previous());
    assert_eq!(a.now().step, 1);
    a.seek(f64::NAN);
    a.seek(1e12);
    assert_eq!(a.time(), a.total);
    a.toggle();
    assert!(a.playing && a.time() == 0.0);
}

/// A deep hole on each side only collides when turning the block over puts them on top of each other.
#[test]
fn both_sides_are_compared_the_way_the_block_is_turned() {
    use justcnc::worker::{Request, compute};
    let warn = |flip, back: [f64; 2]| {
        let mut p = project(50.0, 20.0);
        p.flip = flip;
        let t = tool(Shape::Flat, 3.0);
        for (face, center) in [(Face::Front, [12.0, 15.0]), (Face::Back, back)] {
            p.art.push(Art { name: "c".into(), face, source: Source::Circle { d: 8.0 }, center, angle: 0.0 });
            p.ops.push(Op::new("p", face, t.clone(), OpKind::Pocket { art: p.art.len() - 1, start: 0.0, depth: 11.0 }));
        }
        let s = compute(Request { project: p, meshes: vec![], mesh_id: 0 }, &mut Default::default(), &mut None);
        assert!(s.jobs.iter().all(|j| j.is_ok()));
        s.warnings.iter().any(|w| w.contains("meet"))
    };
    assert!(warn(Flip::LeftRight, [38.0, 15.0]) && !warn(Flip::LeftRight, [12.0, 15.0]) && !warn(Flip::LeftRight, [12.0, 35.0]));
    assert!(warn(Flip::FrontBack, [12.0, 35.0]) && !warn(Flip::FrontBack, [12.0, 15.0]) && !warn(Flip::FrontBack, [38.0, 15.0]));
    let p = Project::default();
    assert_eq!(p.turned(p.turned([3.0, 4.0, -5.0])), [3.0, 4.0, -5.0]);
}

#[test]
fn playback_cuts_each_side_in_its_own_setup() {
    let mut p = project(50.0, 20.0);
    p.art.push(Art { name: "c".into(), face: Face::Back, source: Source::Circle { d: 12.0 }, center: [12.0, 15.0], angle: 0.0 });
    let t = tool(Shape::Flat, 3.0);
    let ops = [(Face::Back, OpKind::Pocket { art: 0, start: 0.0, depth: 4.0 }), (Face::Front, OpKind::Facing { depth: 1.0 })];
    let jobs = ops.into_iter().enumerate().map(|(k, (face, kind))| {
        let o = Op::new("o", face, t.clone(), kind);
        (k, o.name.clone(), face, t.clone(), std::sync::Arc::new(p.calculate(&o, None).unwrap()))
    }).collect();
    let mut a = Player::new(p.blank(0.1, 0.0), jobs);
    a.seek(a.next());
    let least = |g: &Grid| g.z.iter().copied().fold(0.0, f32::min);
    assert!(least(&a.stock()[0]) == 0.0 && (least(&a.stock()[1]) + 4.0).abs() < 1e-4);
    let back = a.stock()[1].z.clone();
    a.seek(a.total);
    assert!((least(&a.stock()[0]) + 1.0).abs() < 1e-4 && a.stock()[1].z == back);
    // Back to the middle of the front side: the finished back must still be there.
    a.seek(a.steps[1].start + 0.3 * (a.total - a.steps[1].start));
    assert!(a.stock()[1].z == back);
    a.seek(0.0);
    assert!(least(&a.stock()[0]) == 0.0 && least(&a.stock()[1]) == 0.0);
}

#[test]
fn built_in_materials_of_older_projects_are_kept() {
    let mut v: serde_json::Value = serde_json::from_str(&Project::default().save()).unwrap();
    for (old, name) in [("Walnut", "Walnut"), ("Mdf", "MDF"), ("Aluminium", "Aluminium")] {
        v["stock"]["material"] = old.into();
        assert_eq!(Project::open(&v.to_string()).unwrap().stock.material.name, name);
    }
    // An own material travels with the project, and its name is safe in G-code.
    let mut p = project(50.0, 20.0);
    p.stock.material = Material { name: "Föhre (alt)".into(), color: [1, 2, 3], grain: 10.0 };
    assert_eq!(Project::open(&p.save()).unwrap(), p);
    let o = Op::new("o", Face::Front, tool(Shape::Flat, 6.0), OpKind::Facing { depth: 1.0 });
    let text = p.gcode(&o, &p.calculate(&o, None).unwrap().path, "o").unwrap();
    assert!(text.is_ascii() && text.contains("Foehre  alt"), "{}", &text[..300]);
}

#[test]
fn tools_have_values_for_single_materials() {
    let mut t = tool(Shape::Flat, 6.0);
    // Libraries without such values look exactly like before.
    let old = serde_json::to_string(&t).unwrap();
    assert!(!old.contains("\"own\"") && serde_json::from_str::<Tool>(&old).unwrap() == t);
    t.own.insert("Oak".into(), Cutting { feed: 700.0, ..t.cutting() });
    let (oak, foam) = (t.on("Oak"), t.on("Foam"));
    assert!(oak.feed == 700.0 && foam.feed == 1000.0 && oak.own.is_empty() && foam.own.is_empty());
    assert_eq!(serde_json::from_str::<Tool>(&serde_json::to_string(&t).unwrap()).unwrap(), t);
}

/// VCarve climbs to the block top and back at every other line end when the model stops
/// a hair before the block does. Ours must stay on the surface.
#[test]
fn finishing_stays_down_between_lines() {
    for gap in [0.0, 0.005, 0.05, 0.3] {
        for angle in [0.0, 90.0, 37.0] {
            let mut m = relief(50.0, 200, |x, y| mountain(x, y) - 20.0);
            m.tris.iter_mut().flatten().for_each(|v| (0..2).for_each(|k| v[k] = v[k] * (1.0 - 2.0 * gap / 50.0) + gap));
            let p = project(50.0, 30.0);
            let f = p.calculate(&op(OpKind::Finish { angle, overrun: 0.0 }, tool(Shape::Ball, 2.0)), Some(&m)).unwrap();
            let count = |k| f.path.moves.iter().filter(|m| m.kind == k).count();
            assert!(count(Kind::Plunge) == 1 && count(Kind::Rapid) <= 3, "gap {gap} angle {angle}");
            // Near the edges the tip never rises above the highest model point there.
            let edge = |x: f64, y: f64, d: f64| x < d || y < d || x > 50.0 - d || y > 50.0 - d;
            let rim = m.tris.iter().flatten().filter(|v| edge(v[0] as f64, v[1] as f64, 2.0)).map(|v| v[2] as f64).fold(f64::MIN, f64::max);
            let high = f.path.moves.iter().filter(|m| m.kind == Kind::Cut && edge(m.p[0], m.p[1], 0.5)).map(|m| m.p[2]).fold(f64::MIN, f64::max);
            assert!(high <= rim + 0.01, "gap {gap} angle {angle}: tip at {high}, model at {rim}");
        }
    }
}

#[test]
fn the_block_follows_the_hand_calmly() {
    for flip in [Flip::LeftRight, Flip::FrontBack] {
        let p = Project { flip, ..project(60.0, 20.0) };
        let start = || Camera::fit(60.0, 60.0, 20.0);
        // Where a point of the block is in the picture, whichever side the view belongs to.
        let seen = |c: &Camera, back: bool| c.project(if back { p.turned([50.0, 10.0, -3.0]) } else { [50.0, 10.0, -3.0] }.map(|v| v as f32), 1.3).unwrap();
        let gap = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
        // However far one drag goes, the block turns over once at most, and never jumps.
        for (dx, dy) in [(0.0, -5.0), (0.0, 5.0), (3.0, -4.0), (-4.0, 3.0)] {
            let (mut c, mut turns) = (start(), 0);
            for _ in 0..2000 {
                let old = seen(&c, turns % 2 == 1);
                turns += usize::from(c.drag(&p, dx, dy));
                assert!(gap(old, seen(&c, turns % 2 == 1)) < 0.03, "jump at {turns} {dx} {dy}");
            }
            assert_eq!(turns, 1, "{dx} {dy}");
        }
        // A shaky hand at the edge changes the side once, not again and again.
        let (mut c, mut turns) = (start(), 0);
        while turns == 0 {
            turns += usize::from(c.drag(&p, 0.0, -2.0));
        }
        for k in 0..500 {
            turns += usize::from(c.drag(&p, 0.0, if k % 2 == 0 { 15.0 } else { -15.0 }));
        }
        assert_eq!(turns, 1);
        // Back the way it came.
        c.release();
        let n = (0..100).filter(|_| c.drag(&p, 0.0, 2.0)).count();
        assert!(n == 1 && c.upright());
        // Turning by a click starts in the same view and ends upright.
        let old = seen(&c, false);
        c.release();
        c.turn(&p);
        assert!(gap(old, seen(&c, true)) < 1e-3);
        while c.settle(0.02) {}
        assert!(c.upright() && c.pitch > 0.1 && c.pitch < 1.5);
    }
}

#[test]
fn the_preview_of_a_model_is_a_solid_block() {
    use justcnc::worker::{Request, compute};
    let mut p = project(50.0, 25.0);
    p.models.push(Model { path: String::new(), turns: vec![], width: 50.0, height_z: 0.0, top_gap: 1.0, center: [25.0, 25.0] });
    let raw = std::sync::Arc::new(relief(50.0, 200, mountain));
    let mut placed = None;
    let mut run = |p: &Project| compute(Request { project: p.clone(), meshes: vec![Some(raw.clone())], mesh_id: 1 }, &mut Default::default(), &mut placed);
    let ends = |g: &Grid| g.z.iter().fold((f32::MAX, f32::MIN), |a, z| (a.0.min(*z), a.1.max(*z)));
    let s = run(&p);
    let (low, high) = ends(s.shape.as_ref().unwrap());
    assert!((high + 1.0).abs() < 0.01 && low > -25.0 && low < -5.0, "{low} {high}");
    // Moving the model or changing the block makes a new shape; nothing rises above the block.
    p.models[0].top_gap = -2.0;
    assert_eq!(ends(run(&p).shape.as_ref().unwrap()).1, 0.0);
    p.stock.width = 60.0;
    let g = run(&p).shape.unwrap();
    assert!((g.nx as f64 - 1.0) * g.res > 59.8);
}

/// Fast moves may never touch material, and all of it must still be removed.
#[test]
fn fast_moves_stay_clear_of_material() {
    let mut p = project(60.0, 20.0);
    let circle = |d, x| Art { name: "c".into(), face: Face::Front, source: Source::Circle { d }, center: [x, 30.0], angle: 0.0 };
    p.art = vec![circle(24.0, 16.0), circle(16.0, 45.0)];
    // Several peaks, so roughing has separate areas on each level.
    let m = relief(60.0, 240, |x, y| -13.0 + 11.0 * ((x * 0.35).sin() * (y * 0.3).cos()).max(-0.4) + 0.4 * (x * 1.7).sin());
    let mut small = tool(Shape::Flat, 3.0);
    small.stepdown = 2.0;
    let mut vbit = tool(Shape::V { angle: 60.0 }, 6.0);
    vbit.stepdown = 1.0;
    let none = Tabs { count: 0, width: 5.0, height: 1.0 };
    let tabs = Tabs { count: 3, width: 4.0, height: 2.0 };
    let list = [
        op(OpKind::Rough { angle: 90.0, allowance: 0.5 }, small.clone()),
        op(OpKind::Rough { angle: 30.0, allowance: 0.0 }, small.clone()),
        op(OpKind::Pocket { art: 0, start: 0.0, depth: 7.0 }, small.clone()),
        op(OpKind::Pocket { art: 1, start: 1.0, depth: 5.0 }, small.clone()),
        op(OpKind::VCarve { art: 1, start: 0.0, max_depth: 4.0 }, vbit),
        op(OpKind::Profile { art: 0, start: 0.0, depth: 20.0, side: Side::Outside, tabs }, small.clone()),
        op(OpKind::Profile { art: 1, start: 2.0, depth: 6.0, side: Side::Inside, tabs: none }, small.clone()),
    ];
    for o in &list {
        let path = p.calculate(o, Some(&m)).unwrap().path;
        // The simulation moves in steps and leaves hairs exactly at the rim of the cutter.
        let slim = Tool { diameter: o.tool.diameter - 0.05, ..o.tool.clone() };
        let mut stock = p.blank(0.1, 0.0);
        let mut at = [0.0, 0.0, path.safe];
        let mut todo = vec![];
        let mut lifts = 0;
        for mv in &path.moves {
            if mv.kind == Kind::Rapid {
                sim::carve_segments(&mut stock, &std::mem::take(&mut todo), &o.tool);
                let before = stock.z.clone();
                sim::carve_segments(&mut stock, &[(at, mv.p)], &slim);
                let depth = before.iter().zip(&stock.z).map(|(a, b)| a - b).fold(0.0, f32::max);
                assert!(depth < 0.01, "{:?}: fast move {depth} mm into material at {:?}", o.kind, mv.p);
                // Sideways only at the safe height.
                assert!((at[0] == mv.p[0] && at[1] == mv.p[1]) || (at[2] == path.safe && mv.p[2] == path.safe));
                lifts += usize::from(mv.p[2] == path.safe && at[2] < path.safe);
            } else {
                todo.push((at, mv.p));
            }
            at = mv.p;
        }
        sim::carve_segments(&mut stock, &todo, &o.tool);
        match &o.kind {
            OpKind::Rough { allowance, .. } => {
                let (gouge, _) = sim::compare(&stock, &p.surface(&m, 0.1));
                assert!(gouge < 0.05, "gouge {gouge}, allowance {allowance}");
            }
            OpKind::Profile { art, start, depth, side, tabs } => {
                assert_eq!(lifts, 1, "one descent is enough");
                // The groove has its full depth all the way round, except on the tabs.
                let a = &p.art[*art];
                let Source::Circle { d } = a.source else { unreachable!() };
                let r = d / 2.0 + if *side == Side::Outside { 1.5 } else { -1.5 };
                let floor = -(start + depth);
                let high = (0..720).map(|k| (k as f64 * 0.5).to_radians().sin_cos()).filter(|(s, c)| stock.sample(a.center[0] + r * c, a.center[1] + r * s) > floor + 0.05).count();
                assert!(if tabs.count == 0 { high == 0 } else { (90..360).contains(&high) }, "{high} of 720 places are too high");
            }
            OpKind::Pocket { art, start, depth } => {
                assert_eq!(lifts, 1);
                let c = p.art[*art].center;
                for (x, y) in [(0.0, 0.0), (4.0, 1.0), (-3.0, -5.0), (0.0, 6.0)] {
                    assert!((stock.sample(c[0] + x, c[1] + y) + start + depth).abs() < 0.01);
                }
            }
            _ => {}
        }
    }
}

/// Hand edits: what is written, what is refused, what is warned about, and when they stop fitting.
#[test]
fn edited_gcode_is_checked() {
    use justcnc::{gcode::{Edits, bare, check_line, stamp}, listing::Listing};
    for post in gcode::posts() {
        let mut p = project(60.0, 20.0);
        p.post = post;
        p.zero[0].anchor = [1, 1];
        p.art = vec![Art { name: "c".into(), face: Face::Front, source: Source::Rect { w: 30.0, h: 20.0 }, center: [30.0, 30.0], angle: 0.0 }];
        let mut o = op(OpKind::Pocket { art: 0, start: 0.0, depth: 4.0 }, tool(Shape::Flat, 6.0));
        let path = p.calculate(&o, None).unwrap().path;
        let base = p.gcode(&o, &path, "a").unwrap();
        let l = Listing::new(&p, &o, &path, "a").unwrap();
        assert_eq!(l.text(p.post.crlf), base);
        assert!(l.warnings.is_empty() && !l.stale && l.edited == 0);
        // Block coordinates come back, except for the rounding.
        let low = |p: &Path| p.moves.iter().map(|m| m.p[2]).fold(f64::MAX, f64::min);
        assert!((low(&l.path) - low(&path)).abs() < 1e-3);
        let last = l.path.moves.last().unwrap().p;
        assert!((0..3).all(|a| (last[a] - path.moves.last().unwrap().p[a]).abs() < 1e-3));

        let cuts: Vec<_> = l.lines.iter().filter(|n| n.kind == Some(Kind::Cut)).collect();
        let (at, line) = (cuts[3].at, cuts[3].from);
        let mut with = |edits: &[(usize, String)]| {
            o.edits = Some(Edits { base: stamp(&base), lines: edits.iter().cloned().collect() });
            Listing::new(&p, &o, &path, "a").unwrap()
        };
        // An added comment changes nothing.
        let n = with(&[(line, format!("( hello )\n{}", bare(&l.lines[line].text)))]);
        assert!(n.warnings.is_empty(), "{:?}", n.warnings);
        assert_eq!((n.edited, n.lines.len(), n.path.moves.len()), (1, l.lines.len() + 1, l.path.moves.len()));
        if p.post.number_step > 0 {
            let numbers: Vec<u32> = n.text(false).lines().filter_map(|l| l.strip_prefix('N')?.split(' ').next()?.parse().ok()).collect();
            assert!(numbers.len() > 10 && numbers.iter().enumerate().all(|(k, v)| *v == 10 * (k as u32 + 1)));
        }
        // Too deep, a fast move through material, and too quick.
        let says = |l: Listing, what: &str| assert!(l.warnings.iter().any(|w| w.contains(what)), "{what}: {:?}", l.warnings);
        says(with(&[(line, format!("G1 X{} Y{} Z{}", at[0], at[1], at[2] - 3.0))]), "deeper");
        says(with(&[(line, format!("G0 X{} Y{} Z{}", at[0], at[1], at[2]))]), "fast move below");
        says(with(&[(line, format!("G1 X{} Y{} Z{} F90000", at[0], at[1], at[2]))]), "Cutting at up to 90000");
        says(with(&[(line, "G1 X500".into())]), "Leaves the area");
        // Without the lift at the end the way out is a fast move in material.
        let gone = with(&[(line, String::new())]);
        assert!(gone.lines[line].no.is_none() && gone.text(false).lines().count() == base.lines().count() - 1);

        // Other comments still fit; other cuts or another zero point do not.
        let keep = o.clone();
        p.stock.material.name = "Teak".into();
        assert!(!Listing::new(&p, &keep, &path, "other name").unwrap().stale);
        p.zero[0].shift[0] += 1.0;
        let l = Listing::new(&p, &keep, &path, "a").unwrap();
        assert!(l.stale && l.edited == 0 && l.lines.iter().all(|n| !n.changed));
        p.ops = vec![Op { file: "Rückseite".into(), ..keep }];
        assert!(Project::open(&p.save()).unwrap() == p);
    }
    for good in ["G1 X1 Y-2.5 F100", "M5", "( a comment )", "%", "G0Z5", "x5", "G2 X1 Y1 I2 J0"] {
        assert!(check_line(good).is_ok(), "{good}");
    }
    for bad in ["5G1 X1", "/G1 X1", "G1 X1 X2", "G1 A5", "G1 Xä", "(open", "-5", "#1=2"] {
        assert!(check_line(bad).is_err(), "{bad}");
    }
}

/// Nobody knows where the machine stands when a file starts, so the first sideways move
/// of every file has to be at the safe height, also for paths that start at the corner.
#[test]
fn files_start_at_the_safe_height() {
    let mut p = project(60.0, 20.0);
    p.art = vec![Art { name: "c".into(), face: Face::Front, source: Source::Rect { w: 63.0, h: 63.0 }, center: [30.0, 30.0], angle: 0.0 }];
    let m = relief(60.0, 60, |x, y| mountain(x, y) - 18.0);
    let ball = tool(Shape::Ball, 3.0);
    let flat = tool(Shape::Flat, 3.0);
    let tabs = Tabs { count: 0, width: 4.0, height: 1.0 };
    let list = [
        op(OpKind::Facing { depth: 1.0 }, flat.clone()),
        op(OpKind::Rough { angle: 90.0, allowance: 0.5 }, flat.clone()),
        op(OpKind::Rough { angle: 0.0, allowance: 0.5 }, flat.clone()),
        op(OpKind::Finish { angle: 90.0, overrun: 0.0 }, ball.clone()),
        op(OpKind::Pocket { art: 0, start: 0.0, depth: 2.0 }, flat.clone()),
        op(OpKind::Profile { art: 0, start: 0.0, depth: 2.0, side: Side::Inside, tabs }, flat.clone()),
    ];
    for post in gcode::posts() {
        p.post = post;
        for anchor in [[0, 0], [1, 1]] {
            p.zero[0].anchor = anchor;
            for o in &list {
                let path = p.calculate(o, Some(&m)).unwrap().path;
                let t = gcode::trace(&p.gcode(o, &path, "a").unwrap()).unwrap();
                let first = t.known[0].unwrap().max(t.known[1].unwrap());
                let k = t.lines.iter().position(|l| *l == first).unwrap();
                assert!(t.known[2].unwrap() < first, "{:?}: height unknown", o.kind);
                for m in &t.path.moves[..=k] {
                    assert!(m.kind == Kind::Rapid && (m.p[2] - path.safe).abs() < 1e-3, "{} {:?} {:?} starts with {m:?}", p.post.name, anchor, o.kind);
                }
            }
        }
    }
}

/// Cuts a path move by move and makes sure that fast moves never touch material.
fn carve_safely(p: &Project, path: &Path, t: &Tool, what: &str) -> Grid {
    alone(|| carve_safely_of(p, path, t, what))
}

/// Many small steps: sharing each one between threads would cost more than it saves.
fn alone<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap().install(f)
}

fn carve_safely_of(p: &Project, path: &Path, t: &Tool, what: &str) -> Grid {
    let slim = Tool { diameter: t.diameter - 0.05, ..t.clone() };
    let mut stock = p.blank(0.1, 0.0);
    let mut at = [0.0, 0.0, path.safe];
    let mut todo = vec![];
    for mv in &path.moves {
        if mv.kind == Kind::Rapid {
            assert!((at[0] == mv.p[0] && at[1] == mv.p[1]) || (at[2] == path.safe && mv.p[2] == path.safe), "{what}: slanted fast move");
            if mv.p[2] < at[2] && mv.p[2] < 0.0 {
                sim::carve_segments(&mut stock, &std::mem::take(&mut todo), t);
                // Straight down, so only what is under the cutter counts.
                let (n, r) = ((slim.radius() / stock.res).ceil() as i64, slim.radius());
                let mut depth = 0.0f64;
                for (i, j) in (-n..=n).flat_map(|i| (-n..=n).map(move |j| (i, j))) {
                    let (x, y) = ((mv.p[0] / stock.res).round() as i64 + i, (mv.p[1] / stock.res).round() as i64 + j);
                    let d = (x as f64 * stock.res - mv.p[0]).hypot(y as f64 * stock.res - mv.p[1]);
                    if d < r && x >= 0 && y >= 0 && (x as usize) < stock.nx && (y as usize) < stock.ny {
                        depth = depth.max(stock.at(x as usize, y as usize) as f64 - mv.p[2] - slim.profile(d));
                    }
                }
                assert!(depth < 0.02, "{what}: fast move {depth} mm into material at {:?}", mv.p);
            }
        } else {
            assert!(mv.kind != Kind::Plunge || (at[0] == mv.p[0] && at[1] == mv.p[1]));
            todo.push((at, mv.p));
        }
        at = mv.p;
    }
    assert!(at[2] == path.safe);
    sim::carve_segments(&mut stock, &todo, t);
    stock
}

/// Share of the cut length with more uncut material on the right than on the left.
fn right_side(p: &Project, path: &Path, t: &Tool) -> f64 {
    alone(|| right_side_of(p, path, t))
}

fn right_side_of(p: &Project, path: &Path, t: &Tool) -> f64 {
    let mut stock = p.blank(0.25, 0.0);
    let mut at = [0.0, 0.0, path.safe];
    let (mut right, mut all) = (0.0, 0.0);
    for mv in &path.moves {
        let d = [mv.p[0] - at[0], mv.p[1] - at[1]];
        let len = d[0].hypot(d[1]);
        if mv.kind == Kind::Cut && len > 0.05 {
            let (m, n) = ([(at[0] + mv.p[0]) / 2.0, (at[1] + mv.p[1]) / 2.0], [d[1] / len, -d[0] / len]);
            let high = |s: f64| { let r = t.radius() * 0.9 * s; let q = [m[0] + n[0] * r, m[1] + n[1] * r]; if (0.0..60.0).contains(&q[0]) && (0.0..60.0).contains(&q[1]) { (stock.sample(q[0], q[1]) - mv.p[2]).max(0.0) } else { 0.0 } };
            let (r, l) = (high(1.0), high(-1.0));
            if (r - l).abs() > 0.05 {
                all += len;
                right += if r > l { len } else { 0.0 };
            }
        }
        sim::carve_segments(&mut stock, &[(at, mv.p)], t);
        at = mv.p;
    }
    right / all
}

use justcnc::ops::{Area, How, Pattern, Way};

struct Moving {
    p: Project,
    m: Mesh,
    surf: Grid,
    flat: Tool,
    ball: Tool,
}

const WAYS: [Way; 3] = [Way::Both, Way::Climb, Way::Conventional];
const THREE: [Option<Pattern>; 4] = [None, Some(Pattern::Cross), Some(Pattern::RingsIn), Some(Pattern::RingsOut)];

/// A block with several peaks, a circle and a letter with a hole.
fn moving() -> Moving {
    let mut p = project(60.0, 20.0);
    p.art = vec![
        Art { name: "a".into(), face: Face::Front, source: Source::Circle { d: 34.0 }, center: [28.0, 32.0], angle: 0.0 },
        Art { name: "b".into(), face: Face::Front, source: Source::Text { text: "O".into(), font: "DejaVu Sans".into(), cap: 36.0 }, center: [30.0, 30.0], angle: 0.0 },
    ];
    let m = relief(60.0, 240, |x, y| -13.0 + 11.0 * ((x * 0.35).sin() * (y * 0.3).cos()).max(-0.4) + 0.4 * (x * 1.7).sin());
    let surf = p.surface(&m, 0.1);
    let flat = Tool { stepdown: 2.0, ..tool(Shape::Flat, 3.0) };
    let ball = Tool { stepover: 0.3, ..tool(Shape::Ball, 3.0) };
    Moving { p, m, surf, flat, ball }
}

impl Moving {
    /// What plain lines leave in the worse of two directions. On steep walls that depends a lot on the direction.
    fn usual(&self, kind: impl Fn(f64) -> OpKind, t: &Tool) -> Vec<f32> {
        let [a, b] = [0.0, 90.0].map(|angle| self.run(kind(angle), How::default(), t).0.z);
        a.iter().zip(&b).map(|(a, b)| a.max(*b)).collect()
    }
    fn run(&self, kind: OpKind, how: How, t: &Tool) -> (Grid, Path, String) {
        let o = Op { how, ..op(kind, t.clone()) };
        let what = format!("{:?} {how:?}", o.kind);
        let path = self.p.calculate(&o, Some(&self.m)).unwrap_or_else(|e| panic!("{what}: {e}")).path;
        (carve_safely(&self.p, &path, t, &what), path, what)
    }
}

#[test]
fn roughing_patterns_are_safe_and_complete() {
    let w = moving();
    let usual = w.usual(|angle| OpKind::Rough { angle, allowance: 0.5 }, &w.flat);
    for pattern in THREE {
        for way in WAYS {
            for ramp in [0.0, 5.0] {
                let how = How { pattern, way, ramp, ..Default::default() };
                let (s, _, what) = w.run(OpKind::Rough { angle: 30.0, allowance: 0.5 }, how, &w.flat);
                let (gouge, _) = sim::compare(&s, &w.surf);
                assert!(gouge < 0.05, "{what}: gouge {gouge}");
                // Everything the usual way removes is gone too, apart from single ridges.
                let more = s.z.iter().zip(&usual).filter(|(a, b)| *a - *b > 2.5).count() as f64 / s.z.len() as f64;
                assert!(more < 0.01, "{what}: {more} left standing");
            }
        }
    }
}

#[test]
fn finishing_patterns_are_safe_and_complete() {
    let w = moving();
    let usual = w.usual(|angle| OpKind::Finish { angle, overrun: 0.0 }, &w.ball);
    for pattern in THREE {
        for way in WAYS {
            let how = How { pattern, way, ..Default::default() };
            let (s, _, what) = w.run(OpKind::Finish { angle: 0.0, overrun: 0.0 }, how, &w.ball);
            let (gouge, _) = sim::compare(&s, &w.surf);
            let more = s.z.iter().zip(&usual).filter(|(a, b)| *a - *b > 0.4).count() as f64 / s.z.len() as f64;
            assert!(gouge < 0.03 && more < 0.002, "{what}: gouge {gouge}, {more} left");
        }
    }
}

#[test]
fn facing_patterns_leave_nothing() {
    let w = moving();
    // Facing leaves nothing, and lies at the right depth.
    for pattern in [None, Some(Pattern::RingsIn), Some(Pattern::RingsOut)] {
        for way in WAYS {
            let t = Tool { stepdown: 0.7, ..tool(Shape::Flat, 6.0) };
            let (s, path, what) = w.run(OpKind::Facing { depth: 1.0 }, How { pattern, way, angle: 20.0, start: 0.5, ..Default::default() }, &t);
            assert!(s.z.iter().all(|z| (*z + 1.5).abs() < 1e-3), "{what}");
            if way != Way::Both {
                let r = right_side(&w.p, &path, &t);
                assert!(if way == Way::Climb { r > 0.8 } else { r < 0.2 }, "{what}: {r} on the right");
            }
        }
    }
}

#[test]
fn pocket_options_keep_shape_and_depth() {
    let w = moving();
    // Pockets: full depth inside, nothing outside, wherever the options lead the tool.
    for art in [0, 1] {
        let shape = w.p.art[art].regions().unwrap();
        for pattern in [None, Some(Pattern::Lines), Some(Pattern::RingsIn), Some(Pattern::RingsOut)] {
            for way in WAYS {
                for (leave, last, ramp) in [(0.0, 0.0, 0.0), (0.4, 0.3, 4.0), (0.0, 0.5, 0.0)] {
                    let how = How { pattern, way, leave, last, ramp, ..Default::default() };
                    let (s, path, what) = w.run(OpKind::Pocket { art, start: 0.0, depth: 5.0 }, how, &w.flat);
                    let (small, large) = (vector::offset(&vector::offset(&shape, -1.5 - leave - 0.02), 1.4), vector::offset(&shape, 0.12 - leave));
                    let (mut inside, mut full) = (0, 0);
                    for j in 0..s.ny {
                        for i in 0..s.nx {
                            let q = [i as f64 * s.res, j as f64 * s.res];
                            let z = s.at(i, j);
                            if vector::contains(&small, q) {
                                inside += 1;
                                full += usize::from(z < -4.99);
                            }
                            assert!(z > -0.01 || vector::contains(&large, q), "{what}: cut outside at {q:?}");
                        }
                    }
                    assert!(full as f64 > 0.995 * inside as f64, "{what}: {full} of {inside}");
                    if ramp > 0.0 {
                        // Never steeper than asked, apart from the way down through cleared space.
                        for w in path.moves.windows(2).filter(|w| w[1].kind == Kind::Cut && w[1].p[2] < w[0].p[2] - 0.01) {
                            let run = (w[1].p[0] - w[0].p[0]).hypot(w[1].p[1] - w[0].p[1]);
                            assert!((w[0].p[2] - w[1].p[2]) / run < 4.2f64.to_radians().tan(), "{what}: {w:?}");
                        }
                    }
                    if way != Way::Both && last == 0.0 && art == 0 && pattern != Some(Pattern::Lines) {
                        let r = right_side(&w.p, &path, &w.flat);
                        assert!(if way == Way::Climb { r > 0.8 } else { r < 0.2 }, "{what}: {r} on the right");
                    }
                }
            }
        }
    }
}

#[test]
fn cutout_options_keep_size_and_tabs() {
    let w = moving();
    // Cut-outs with a last pass keep their tabs, and the part its size.
    for (side, way) in [(Side::Outside, Way::Both), (Side::Outside, Way::Conventional), (Side::Inside, Way::Both), (Side::Inside, Way::Conventional)] {
        for (leave, last, ramp) in [(0.0, 0.0, 2.0), (0.0, 0.4, 0.0), (0.3, 0.4, 0.5)] {
            let how = How { way, leave, last, ramp, ..Default::default() };
            let (s, path, what) = w.run(OpKind::Profile { art: 0, start: 0.0, depth: 20.0, side, tabs: Tabs { count: 3, width: 4.0, height: 2.0 } }, how, &w.flat);
            let sign = if side == Side::Outside { 1.0 } else { -1.0 };
            let ring = |d: f64| (0..720).map(|k| (k as f64 * 0.5).to_radians().sin_cos()).map(|(a, b)| s.sample(28.0 + (17.0 + sign * d) * b, 32.0 + (17.0 + sign * d) * a)).collect::<Vec<_>>();
            assert!(ring(leave - 0.15).iter().all(|z| *z > -0.01), "{what}: cuts into the part");
            assert!(ring(leave + 0.15).iter().all(|z| *z < -17.9), "{what}: leaves more than asked");
            let groove = ring(leave + 1.5);
            let changes = (0..720).filter(|k| (groove[*k] > -19.0) != (groove[(k + 1) % 720] > -19.0)).count();
            assert_eq!(changes, 6, "{what}: three tabs");
            let tabs = groove.iter().filter(|z| **z > -18.5).count() as f64 / 720.0 * std::f64::consts::TAU * (17.0 + sign * 1.5);
            assert!((tabs - 12.0).abs() < 3.0, "{what}: tabs together {tabs} mm");
            // Without a last pass there is material on both sides, only the pass itself shows the direction.
            let area: f64 = path.moves.windows(2).filter(|w| w[1].kind == Kind::Cut).map(|w| (w[0].p[0] - 28.0) * (w[1].p[1] - 32.0) - (w[1].p[0] - 28.0) * (w[0].p[1] - 32.0)).sum();
            assert_eq!(area > 0.0, (side == Side::Inside) == (way == Way::Both), "{what}: turns the wrong way");
        }
    }
}

#[test]
fn depths_and_areas_of_3d_toolpaths() {
    let mut w = moving();
    // Start depth, depth limit, rest and area of the 3D toolpaths.
    let (s, path, _) = w.run(OpKind::Rough { angle: 90.0, allowance: 0.0 }, How { start: 3.0, limit: 9.0, ..Default::default() }, &w.flat);
    let cut: Vec<f64> = path.moves.iter().filter(|m| m.kind != Kind::Rapid).map(|m| m.p[2]).collect();
    assert!(cut.iter().all(|z| *z >= -9.0 - 1e-6) && s.z.iter().any(|z| *z < -8.9));
    assert!(path.moves.iter().find(|m| m.kind == Kind::Plunge).unwrap().p[2] >= -5.0 - 1e-6, "the first level is one pass below the start depth");
    let (s, ..) = w.run(OpKind::Finish { angle: 90.0, overrun: 0.0 }, How { limit: 6.0, leave: 0.5, ..Default::default() }, &w.ball);
    let low = s.z.iter().copied().fold(0.0, f32::min);
    assert!((low + 6.0).abs() < 0.01, "{low}");
    let (s, ..) = w.run(OpKind::Finish { angle: 90.0, overrun: 0.0 }, How { leave: 0.5, ..Default::default() }, &w.ball);
    let mut raised = w.surf.clone();
    raised.z.iter_mut().for_each(|z| *z += 0.5);
    let (thin, _) = sim::compare(&s, &raised);
    assert!(thin < 0.05, "{thin} mm less than asked");
    for (kind, t) in [(OpKind::Rough { angle: 0.0, allowance: 0.0 }, &w.flat), (OpKind::Finish { angle: 0.0, overrun: 0.0 }, &w.ball)] {
        for art in [0, 1] {
            let shape = vector::offset(&w.p.art[art].regions().unwrap(), 1.65);
            let mut done = vec![];
            for pattern in THREE {
                for way in WAYS {
                    let (s, _, what) = w.run(kind.clone(), How { pattern, way, area: Area::Art(art), ..Default::default() }, t);
                    let cut: Vec<(usize, usize)> = (0..s.ny).flat_map(|j| (0..s.nx).map(move |i| (i, j))).filter(|(i, j)| s.at(*i, *j) < -0.05).collect();
                    assert!(cut.iter().all(|(i, j)| vector::contains(&shape, [*i as f64 * s.res, *j as f64 * s.res])), "{what}: leaves its area");
                    done.push(cut.len() as f64);
                }
            }
            assert!(done.iter().all(|n| (n / done[0] - 1.0).abs() < 0.06), "{done:?}");
        }
    }
    let nowhere = Op { how: How { area: Area::Art(usize::MAX), ..Default::default() }, ..op(OpKind::Finish { angle: 0.0, overrun: 0.0 }, w.ball.clone()) };
    assert!(w.p.calculate(&nowhere, Some(&w.m)).is_err());
    // Options survive saving; older files without them still open.
    w.p.ops = vec![nowhere, op(OpKind::Facing { depth: 1.0 }, w.flat.clone())];
    let text = w.p.save();
    assert!(Project::open(&text).unwrap() == w.p && text.matches("\"how\"").count() == 1);
}
