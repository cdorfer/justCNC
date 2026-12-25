//! Makes the pictures for the README with the real window and a computed mountain:
//! JUSTCNC_PICTURES=folder cargo test --release --test pictures -- --ignored
use eframe::egui;
use egui_kittest::{Harness, kittest::Queryable};
use justcnc::{app::{App, Step}, mesh::Mesh, project::*};
use std::path::PathBuf;

/// Smooth random values between -1 and 1.
fn noise(x: f64, y: f64) -> f64 {
    let dot = |i: f64, j: f64| {
        let h = (i * 127.1 + j * 311.7).sin() * 43758.5453;
        let (s, c) = (h.fract() * std::f64::consts::TAU).sin_cos();
        c * (x - i) + s * (y - j)
    };
    let (i, j) = (x.floor(), y.floor());
    let fade = |t: f64| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let (u, v) = (fade(x - i), fade(y - j));
    let mix = |a: f64, b: f64, t: f64| a + (b - a) * t;
    1.5 * mix(mix(dot(i, j), dot(i + 1.0, j), u), mix(dot(i, j + 1.0), dot(i + 1.0, j + 1.0), u), v)
}

/// Sharp ridges with finer ones on their flanks.
fn mountain(x: f64, y: f64) -> f64 {
    let (px, py) = (x + 0.12 * noise(x * 3.0 + 7.0, y * 3.0), y + 0.12 * noise(x * 3.0, y * 3.0 + 9.0));
    let (mut sum, mut size, mut f, mut last) = (0.0, 0.5, 2.1, 1.0);
    for k in 0..7 {
        let r = (1.0 - noise(px * f + 3.7 * k as f64 + 1.3, py * f + 5.1).abs()).powi(2);
        sum += r * size * last;
        last = r.clamp(0.0, 1.0);
        size *= 0.5;
        f *= 2.03;
    }
    let peak = (-((x - 0.52).powi(2) + (y - 0.6).powi(2)) / 0.09).exp();
    sum * (0.35 + 0.95 * peak) + 0.35 * peak
}

fn settle(h: &mut Harness<App>) {
    for _ in 0..4000 {
        h.step();
        if h.state().current().is_some() {
            return h.run_steps(3);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the calculation did not finish");
}

#[test]
#[ignore = "only for new pictures"]
fn readme_pictures() {
    let out = PathBuf::from(std::env::var("JUSTCNC_PICTURES").expect("set JUSTCNC_PICTURES to a folder"));
    let dir = std::env::temp_dir().join(format!("justcnc-pictures-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let n = 480;
    let v = |i: i32, j: i32| { let (x, y) = (i as f64 / n as f64, j as f64 / n as f64); [i as f32 / 4.0, j as f32 / 4.0, 22.0 * mountain(x, y) as f32] };
    let tris = (0..n).flat_map(|j| (0..n).flat_map(move |i| [[v(i, j), v(i + 1, j), v(i + 1, j + 1)], [v(i, j), v(i + 1, j + 1), v(i, j + 1)]])).collect();
    let stl = dir.join("Mountain.stl");
    std::fs::write(&stl, Mesh { tris }.to_stl()).unwrap();

    let tools = dir.join("tools.json");
    let mut h = Harness::builder().with_size([1360.0, 860.0]).with_pixels_per_point(1.5).wgpu().build_eframe(move |cc| App::with_tools(cc, Some(tools)));
    settle(&mut h);
    let shot = |h: &mut Harness<App>, name: &str| {
        h.run_steps(3);
        h.render().unwrap().save(out.join(format!("{name}.png"))).unwrap();
    };
    h.state_mut().load_model(&stl);
    h.state_mut().project.models[0].top_gap = 1.0;
    let text = |t: &str, cap| Source::Text { text: t.into(), font: "DejaVu Serif".into(), cap };
    let a = h.state_mut().add_art(Face::Back, "Inscription", text("Summit\n2026 m", 13.0));
    h.state_mut().project.art[a].center = [60.0, 64.0];
    let b = h.state_mut().add_art(Face::Back, "Frame", Source::Circle { d: 104.0 });
    h.state_mut().add_op(Face::Back, OpKind::Facing { depth: 1.0 });
    h.state_mut().add_op(Face::Back, OpKind::VCarve { art: a, start: 1.0, max_depth: 2.0 });
    h.state_mut().add_op(Face::Back, OpKind::Profile { art: b, start: 1.0, depth: 1.0, side: justcnc::ops::Side::On, tabs: justcnc::ops::Tabs { count: 0, width: 6.0, height: 2.0 } });
    let v = h.state().tools.iter().position(|t| matches!(t.shape, justcnc::tool::Shape::V { .. })).unwrap();
    let vbit = h.state().tools[v].clone();
    h.state_mut().project.ops[2].tool = vbit;
    h.state_mut().project.ops[2].name = "Frame".into();
    h.state_mut().add_op(Face::Front, OpKind::Facing { depth: 1.0 });
    h.state_mut().add_op(Face::Front, OpKind::Rough { angle: 90.0, allowance: 0.5 });
    h.state_mut().add_op(Face::Front, OpKind::Finish { angle: 90.0, overrun: 0.0 });
    settle(&mut h);
    let s = h.state().current().unwrap();
    println!("warnings {:?}, check {:?}", s.warnings, s.check);
    assert!(s.jobs.iter().all(|j| j.is_ok()), "{:?}", s.jobs.iter().filter_map(|j| j.as_ref().err()).collect::<Vec<_>>());

    // A little closer than usual.
    h.state_mut().cam.dist *= 0.9;
    h.state_mut().go(Step::Design);
    h.state_mut().turn_to(Face::Front);
    h.run_steps(60);
    shot(&mut h, "design");
    h.state_mut().go(Step::Toolpaths);
    h.run_steps(5);
    h.query_all_by_label("3D roughing").next().unwrap().click();
    h.run_steps(5);
    shot(&mut h, "toolpaths");
    h.state_mut().turn_to(Face::Back);
    h.run_steps(60);
    h.query_all_by_label("V-carve").next().unwrap().click();
    h.run_steps(5);
    shot(&mut h, "back");
    h.state_mut().view_gcode(4);
    h.run_steps(60);
    let line = { let v = h.state().viewer.as_ref().unwrap(); let l = v.listing.as_ref().unwrap().as_ref().ok().unwrap(); let n = &l.lines[14]; format!("{}: {}", n.no.unwrap(), n.text) };
    h.get_by_label(&line).click();
    for _ in 0..900 {
        h.key_press(egui::Key::ArrowDown);
    }
    h.run_steps(5);
    shot(&mut h, "gcode");

    // The simulation, side by side: a few pictures of the short steps, more of the long ones.
    h.state_mut().go(Step::Simulate);
    h.run_steps(5);
    let steps: Vec<(f64, f64)> = h.state().player.as_ref().unwrap().steps.iter().map(|s| (s.start, s.end)).collect();
    let mut k = 0;
    for ((from, to), n) in steps.into_iter().zip([4, 12, 4, 4, 18, 26]) {
        for i in 0..n {
            let p = h.state_mut().player.as_mut().unwrap();
            p.playing = false;
            p.seek(from + (to - from) * (i as f64 + 0.5) / n as f64);
            // Time for the block to turn over.
            h.run_steps(if i == 0 { 60 } else { 2 });
            shot(&mut h, &format!("frame_{k:02}"));
            k += 1;
        }
    }
    let end = h.state().player.as_ref().unwrap().total;
    h.state_mut().player.as_mut().unwrap().seek(end);
    shot(&mut h, "finished");
    std::fs::remove_dir_all(&dir).unwrap();
}
