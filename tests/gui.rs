//! Drives the real window contents without a screen. Pictures go to $JUSTCNC_SHOTS when it is set.
use eframe::egui;
use egui_kittest::{Harness, kittest::Queryable};
use justcnc::{app::{App, load_tools}, gcode, mesh::Mesh, project::*, tool::default_tools};
use std::path::PathBuf;

fn settle(h: &mut Harness<App>) {
    for _ in 0..1500 {
        h.step();
        if h.state().current().is_some() {
            h.run_steps(3);
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the calculation did not finish");
}

fn shot(h: &mut Harness<App>, name: &str) {
    let img = h.render().expect("rendering failed");
    if let Ok(d) = std::env::var("JUSTCNC_SHOTS") {
        img.save(PathBuf::from(d).join(format!("{name}.png"))).unwrap();
    }
}

fn click(h: &mut Harness<App>, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
}

/// Picks an entry of the menu, which comes after list rows of the same name.
fn add(h: &mut Harness<App>, op: &str) {
    click(h, "+ Add toolpath");
    let n = h.state().project.ops.len();
    h.query_all_by_label(op).last().unwrap().click();
    h.run_steps(3);
    assert_eq!(h.state().project.ops.len(), n + 1, "{op} was not added");
}

/// Pixels in the warning red used for parts outside the block.
fn red_pixels(h: &mut Harness<App>) -> usize {
    let img = h.render().unwrap();
    img.enumerate_pixels().filter(|(x, y, p)| *x > 330 && *y > 60 && p[0] > 110 && p[0] as u32 > 5 * p[1] as u32 / 2 && p[0] as u32 > 5 * p[2] as u32 / 2).count()
}

/// Drags the 3D view with the mouse, in small steps like a real hand.
fn drag(h: &mut Harness<App>, dx: f32, dy: f32) {
    let from = egui::pos2(840.0, 460.0);
    h.hover_at(from);
    h.run_steps(1);
    h.drag_at(from);
    h.run_steps(1);
    for k in 1..=20 {
        h.hover_at(from + egui::vec2(dx, dy) * (k as f32 / 20.0));
        h.run_steps(1);
    }
    h.drop_at(from + egui::vec2(dx, dy));
    h.run_steps(40);
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("justcnc-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Never touches the real tool library of whoever runs the tests.
fn app(dir: &std::path::Path) -> Harness<'static, App> {
    let tools = dir.join("tools.json");
    let mut h = Harness::builder().with_size([1360.0, 860.0]).wgpu().build_eframe(move |cc| App::with_tools(cc, Some(tools)));
    settle(&mut h);
    h
}

#[test]
fn all_five_steps() {
    let dir = folder("steps");
    let stl = std::env::var("JUSTCNC_STL").map(PathBuf::from).unwrap_or_else(|_| {
        let f = |x: f32, y: f32| 14.0 * (-((x - 50.0).powi(2) + (y - 60.0).powi(2)) / 600.0).exp();
        let v = |i: i32, j: i32| [i as f32, j as f32, f(i as f32, j as f32)];
        let tris = (0..120).flat_map(|j| (0..120).flat_map(move |i| [[v(i, j), v(i + 1, j), v(i + 1, j + 1)], [v(i, j), v(i + 1, j + 1), v(i, j + 1)]])).collect();
        let p = dir.join("hill.stl");
        std::fs::write(&p, Mesh { tris }.to_stl()).unwrap();
        p
    });
    let mut h = app(&dir);

    // 1 Setup
    assert!(h.query_by_label("justCNC").is_none());
    click(&mut h, "centre");
    click(&mut h, "Machine bed");
    // Turn the block over by hand.
    assert!(h.state().face() == Face::Front && h.query_all_by_role(egui::accesskit::Role::Button).all(|b| !format!("{b:?}").contains("Back side")));
    let view = |h: &Harness<App>| (h.state().cam.yaw, h.state().cam.pitch);
    drag(&mut h, 0.0, -100.0);
    assert_eq!(h.state().face(), Face::Front, "tilting must not turn it over");
    drag(&mut h, 0.0, -140.0);
    assert_eq!(h.state().face(), Face::Back);
    shot(&mut h, "0_turned_by_hand");
    let still = view(&h);
    h.run_steps(60);
    assert_eq!(view(&h), still, "the block must not move by itself");
    // A double-click straightens the view and keeps the side.
    // The harness lets a quarter of a second pass with every event.
    h.ctx.options_mut(|o| o.input_options.max_double_click_delay = 3.0);
    let at = egui::pos2(840.0, 460.0);
    h.hover_at(at);
    h.run_steps(1);
    for _ in 0..2 {
        h.drag_at(at);
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(60);
    assert_eq!((h.state().face(), h.state().cam.upright(), view(&h)), (Face::Back, true, (-0.55, 0.85)));
    h.get_by_label("Back side");
    click(&mut h, "rear right");
    shot(&mut h, "0_turned");
    h.state_mut().turn_to(Face::Front);
    h.run_steps(60);
    settle(&mut h);
    shot(&mut h, "1_setup");
    assert_eq!(h.state().project.zero, [Zero { anchor: [1, 1], shift: [0.0; 2], z: ZeroZ::Bed }, Zero { anchor: [2, 2], ..Default::default() }]);

    // 2 Design
    click(&mut h, "Next: Design");
    h.state_mut().load_model(&stl);
    settle(&mut h);
    let inside = red_pixels(&mut h);
    let home = h.state().project.models[0].clone();
    h.state_mut().project.models[0].center[0] += 15.0;
    settle(&mut h);
    let outside = red_pixels(&mut h);
    shot(&mut h, "2_design_outside");
    // The red X arrow of the zero marker accounts for a few hundred.
    assert!(inside < 500 && outside > inside + 3000, "marked pixels: {inside} inside, {outside} sticking out");
    assert!(h.state().current().unwrap().warnings.iter().any(|w| w.contains("past the sides")));
    h.state_mut().project.models[0] = Model { top_gap: 1.0, ..home.clone() };
    // A second STL on top of the first one.
    h.state_mut().load_model(&stl);
    h.state_mut().project.models[1].width = 30.0;
    settle(&mut h);
    assert_eq!(h.state().project.models.len(), 2);
    shot(&mut h, "2_design_front");
    click(&mut h, "Remove");
    assert_eq!(h.state().project.models.len(), 1);
    h.state_mut().turn_to(Face::Back);
    h.run_steps(20);
    let font = "DejaVu Serif".to_string();
    h.state_mut().add_art(Face::Back, "Inscription", Source::Text { text: "Säntis\n2502 m".into(), font, cap: 13.0 });
    settle(&mut h);
    shot(&mut h, "3_design_back");

    // 3 Toolpaths, added through the menu
    click(&mut h, "Toolpaths");
    for op in ["Facing", "V-carve"] {
        add(&mut h, op);
    }
    h.state_mut().turn_to(Face::Front);
    h.run_steps(20);
    for op in ["Facing", "3D roughing", "3D finishing"] {
        add(&mut h, op);
    }
    settle(&mut h);
    shot(&mut h, "4_toolpaths");
    // Options of a toolpath: rings instead of lines, inside the STL, with a start depth that is not true.
    click(&mut h, "3D roughing");
    let k = h.state().project.ops.iter().position(|o| matches!(o.kind, OpKind::Rough { .. })).unwrap();
    let plain = h.state().current().unwrap().jobs[k].as_ref().unwrap().path.moves.len();
    let pick = |h: &mut Harness<App>, from: &str, to: &str| {
        h.query_all_by_role(egui::accesskit::Role::ComboBox).find(|n| n.value().is_some_and(|v| v == from)).unwrap_or_else(|| panic!("no choice shows '{from}'")).click();
        h.run_steps(3);
        click(h, to);
    };
    pick(&mut h, "Lines", "Rings, inwards");
    pick(&mut h, "Either way", "Climb");
    pick(&mut h, "Whole block", "STL only");
    h.state_mut().project.ops[k].how.start = 4.0;
    h.state_mut().project.ops[k].how.ramp = 5.0;
    settle(&mut h);
    use justcnc::ops::{Area, How, Pattern, Way};
    assert_eq!(h.state().project.ops[k].how, How { pattern: Some(Pattern::RingsIn), way: Way::Climb, area: Area::Model, start: 4.0, ramp: 5.0, ..Default::default() });
    let s = h.state().current().unwrap();
    assert!(s.jobs[k].as_ref().unwrap().path.moves.len() != plain);
    assert!(s.warnings.iter().any(|w| w.contains("starts at a depth of 4 mm, but up to 3.0 mm")), "{:?}", s.warnings);
    assert!(h.query_by_label("Line angle").is_none());
    shot(&mut h, "4_options");
    // With the true start depth there is nothing to warn about.
    h.state_mut().project.ops[k].how.start = 1.0;
    settle(&mut h);
    assert!(!h.state().current().unwrap().warnings.iter().any(|w| w.contains("starts at a depth")), "{:?}", h.state().current().unwrap().warnings);
    h.state_mut().project.ops[k].how = How::default();
    click(&mut h, "3D finishing");
    settle(&mut h);
    assert!(h.state().current().unwrap().check.unwrap().0 < 0.05);
    // Clicking a toolpath of the other side turns the block to it.
    click(&mut h, "V-carve");
    assert_eq!(h.state().face(), Face::Back);
    h.run_steps(20);
    shot(&mut h, "4_toolpaths_back");

    // 4 Simulate starts by itself
    click(&mut h, "Next: Simulate");
    assert!(h.state().player.as_ref().unwrap().time() > 0.0);
    click(&mut h, "Pause");
    let t = h.state().player.as_ref().unwrap().time();
    h.run_steps(3);
    assert_eq!(h.state().player.as_ref().unwrap().time(), t);
    click(&mut h, "Next");
    let p = h.state_mut().player.as_mut().unwrap();
    assert_eq!(p.now().step, 1);
    assert_eq!(p.steps.iter().map(|s| s.face).collect::<Vec<_>>(), [Face::Back, Face::Back, Face::Front, Face::Front, Face::Front]);
    p.seek(p.steps[1].start + 0.6 * (p.steps[1].end - p.steps[1].start));
    h.run_steps(20);
    assert_eq!(h.state().face(), Face::Back);
    shot(&mut h, "5_simulate_back");
    // The block turns over by itself when the job goes on with the front.
    let p = h.state_mut().player.as_mut().unwrap();
    p.seek(p.steps[4].start + 0.5 * (p.steps[4].end - p.steps[4].start));
    h.run_steps(20);
    assert_eq!(h.state().face(), Face::Front);
    shot(&mut h, "5_simulate");
    // Looking at the other side does not disturb the simulation.
    let t = h.state().player.as_ref().unwrap().time();
    h.state_mut().turn_to(Face::Back);
    h.run_steps(20);
    assert!(h.state().face() == Face::Back && h.state().player.as_ref().unwrap().time() == t);
    let clock = std::time::Instant::now();
    click(&mut h, "Play");
    h.run_steps(60);
    println!("60 frames of playback: {:?}", clock.elapsed());

    // 5 Export
    click(&mut h, "Next: Export");
    assert!(h.state().player.is_none());
    shot(&mut h, "6_export");
    let files = h.state().gcode_files().unwrap();
    assert_eq!(files.len(), 5);
    assert!(files[0].0.starts_with("01_back_Facing") && files[1].0.starts_with("02_back_V_carve") && files[4].0.starts_with("05_front_3D_finishing"));
    assert!(files[4].1.contains("centre, Z0 on machine bed") && files[0].1.contains("rear right, Z0 on block top"));
    for (n, text) in &files {
        gcode::read(text.as_bytes()).unwrap();
        if let Ok(d) = std::env::var("JUSTCNC_SHOTS") {
            std::fs::write(PathBuf::from(&d).join(n), text).unwrap();
        }
    }
    // Leaving a file out keeps the numbers of the others.
    click(&mut h, "03_front_Facing");
    let some = h.state().gcode_files().unwrap();
    assert!(some.len() == 4 && some[2].0.starts_with("04_front"));

    // Any edit blocks export until the new result is there, and broken jobs stay blocked.
    h.state_mut().project.stock.safe = 8.0;
    assert!(h.state().gcode_files().is_err());
    settle(&mut h);
    assert!(h.state().gcode_files().unwrap()[0].1.contains("Z8.000"));
    h.state_mut().project.stock.thickness = 1.5;
    settle(&mut h);
    assert!(h.state().gcode_files().is_err());
    shot(&mut h, "7_blocked");
    h.state_mut().project.stock.thickness = 40.0;

    // Fit block, then save and open again.
    click(&mut h, "Setup");
    click(&mut h, "Fit block to STL");
    settle(&mut h);
    h.run_steps(10);
    click(&mut h, "Fit block");
    settle(&mut h);
    let (s, low) = (h.state().project.stock.clone(), h.state().current().unwrap().placed.as_ref().unwrap().bounds().0[2]);
    assert!((s.width - 120.0).abs() < 0.02 && (s.thickness - (-low + 10.0 + 1.0)).abs() < 0.02, "{s:?} {low}");
    let file = dir.join("a.justcnc");
    std::fs::write(&file, h.state().project.save()).unwrap();
    let before = h.state().project.clone();
    h.state_mut().open(&file);
    settle(&mut h);
    assert!(h.state().project == before && h.state().current().unwrap().placed.is_some());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn tool_library_keeps_every_tool() {
    let dir = folder("tools");
    let path = dir.join("tools.json");
    let mut h = app(&dir);
    h.state_mut().add_op(Face::Front, OpKind::Facing { depth: 1.0 });
    settle(&mut h);
    click(&mut h, "Tool library");
    h.run_steps(5);
    shot(&mut h, "8_library");
    click(&mut h, "+ New tool");
    click(&mut h, "Duplicate");
    let names: Vec<String> = h.state().tools.iter().map(|t| t.name.clone()).collect();
    assert!(names.contains(&"New tool".into()) && names.contains(&"New tool 2".into()), "{names:?}");
    assert_eq!(load_tools(Some(&path)).0, h.state().tools);
    // Editing the library leaves existing toolpaths alone.
    let used = h.state().project.ops[0].tool.clone();
    h.state_mut().tools[0].feed = 1234.0;
    h.run_steps(3);
    assert_eq!(h.state().project.ops[0].tool, used);
    assert_eq!(load_tools(Some(&path)).0[0].feed, 1234.0);
    // Deleting asks first.
    let n = h.state().tools.len();
    click(&mut h, "Delete");
    assert_eq!(h.state().tools.len(), n);
    click(&mut h, "Delete tool");
    assert_eq!((h.state().tools.len(), load_tools(Some(&path)).0.len()), (n - 1, n - 1));

    std::fs::write(&path, "{ broken").unwrap();
    let (t, note) = load_tools(Some(&path));
    assert!(t == default_tools() && note.is_some());
    assert_eq!(std::fs::read_to_string(dir.join("tools.damaged.json")).unwrap(), "{ broken");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn materials_bring_their_cutting_values() {
    let dir = folder("cutting");
    let mut h = app(&dir);
    let oak = h.state().settings.materials[1].clone();
    let feeds = |h: &Harness<App>| h.state().project.ops.iter().map(|o| o.tool.feed).collect::<Vec<_>>();
    for _ in 0..2 {
        h.state_mut().add_op(Face::Front, OpKind::Facing { depth: 1.0 });
    }
    assert_eq!(feeds(&h), [4000.0, 4000.0]);

    // From the material to the tool: switch own values on there.
    click(&mut h, "Settings");
    click(&mut h, "Materials");
    click(&mut h, "Hardwood");
    let row = h.query_all_by_label("End mill 6 mm").last().unwrap();
    row.click();
    h.run_steps(4);
    assert_eq!((h.state().values_for.as_deref(), h.state().setting), (Some("Hardwood"), None));
    assert!(h.state().tools[0].own.is_empty(), "looking must not change anything");
    click(&mut h, "Own values for this material");
    h.state_mut().tools[0].own.get_mut("Hardwood").unwrap().feed = 2500.0;
    h.run_steps(4);
    shot(&mut h, "10_library_material");
    assert_eq!(load_tools(Some(&dir.join("tools.json"))).0[0].on("Hardwood").feed, 2500.0);
    assert_eq!(feeds(&h), [4000.0, 4000.0], "the block is still softwood");

    // The second toolpath was adjusted by hand and must stay as it is.
    h.state_mut().project.ops[1].tool.feed = 3100.0;
    h.state_mut().choose_material(oak.clone());
    settle(&mut h);
    assert_eq!(feeds(&h), [2500.0, 3100.0]);
    h.get_by_label("Toolpaths with new cutting values for Hardwood: 1\nToolpaths that keep their own values: 1");
    h.state_mut().add_op(Face::Front, OpKind::Rough { angle: 90.0, allowance: 0.5 });
    assert_eq!(feeds(&h)[2], 2500.0, "new toolpaths start with the values for the block");
    let k = h.state().project.ops.len() - 1;
    let text = h.state().project.ops[k].tool.clone();
    assert!(text.own.is_empty());

    // A name in use is not taken over, not even while typing.
    let renamed = Material { name: "Oak".into(), ..oak.clone() };
    h.state_mut().change_material(1, renamed);
    assert!(h.state().project.stock.material.name == "Oak" && h.state().tools[0].on("Oak").feed == 2500.0 && h.state().tools[0].own.len() == 1);
    click(&mut h, "Settings");
    click(&mut h, "Materials");
    shot(&mut h, "10_material_tools");
    click(&mut h, "Duplicate");
    assert_eq!(h.state().tools[0].on("Oak 2").feed, 2500.0);
    let field = h.get_all_by_role(egui::accesskit::Role::TextInput).last().unwrap();
    field.focus();
    h.run_steps(2);
    h.key_press(egui::Key::End);
    h.run_steps(1);
    for _ in 0..2 {
        h.key_press(egui::Key::Backspace);
        h.run_steps(2);
    }
    let names = |h: &Harness<App>| h.state().settings.materials.iter().map(|m| m.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&h).iter().filter(|n| *n == "Oak").count(), 1, "{:?}", names(&h));
    h.get_by_label("Another material has this name");
    assert_eq!(h.state().tools[0].own.len(), 2, "no values may get lost");

    // Deleting a material deletes its values, but not those in toolpaths.
    click(&mut h, "Delete");
    click(&mut h, "Delete material");
    assert_eq!(h.state().tools[0].own.keys().collect::<Vec<_>>(), ["Oak"]);
    h.state_mut().choose_material(default_materials().remove(0));
    assert_eq!(feeds(&h), [4000.0, 3100.0, 4000.0]);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Own file names, and the G-code viewer from sorting to a changed line in the export.
#[test]
fn renamed_and_edited_gcode() {
    let dir = folder("gcode");
    let mut h = app(&dir);
    let stl = std::env::var("JUSTCNC_STL").ok().map(PathBuf::from);
    h.state_mut().add_op(Face::Front, OpKind::Facing { depth: 1.0 });
    let art = h.state_mut().add_art(Face::Front, "Circle", Source::Circle { d: 30.0 });
    h.state_mut().add_op(Face::Front, OpKind::Pocket { art, start: 1.0, depth: 4.0 });
    if let Some(stl) = &stl {
        h.state_mut().load_model(stl);
        h.state_mut().add_op(Face::Front, OpKind::Finish { angle: 90.0, overrun: 0.0 });
    }
    click(&mut h, "Export");
    settle(&mut h);

    // Typing a name; the calculation does not run again for it.
    h.query_all_by_label("Rename").nth(1).unwrap().click();
    h.run_steps(3);
    let field = h.get_by_role(egui::accesskit::Role::TextInput);
    field.focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.get_by_role(egui::accesskit::Role::TextInput).type_text("2_Tasche für Säntis.NC");
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    let files = h.state().gcode_files().expect("a name needs no new calculation");
    assert_eq!(files[1].0, "2_Tasche_fuer_Saentis.NC");
    assert!(files[1].1.contains("( 2_Tasche_fuer_Saentis )"));
    // The same name twice would overwrite one of the files.
    h.state_mut().rename_file(0, "2_tasche_fuer_saentis");
    assert!(h.state().gcode_files().unwrap_err().contains("Two files"));
    h.state_mut().rename_file(0, "../../");
    assert_eq!(h.state().gcode_files().unwrap()[0].0, "01_front_Facing.NC");

    // Sorting by depth puts the deepest lines first; the file stays as it is.
    h.query_all_by_label("View G-code").nth(1).unwrap().click();
    h.run_steps(5);
    shot(&mut h, "9_gcode");
    let before = h.state().gcode_files().unwrap();
    click(&mut h, "Sort by Z");
    h.run_steps(3);
    let rows = |h: &Harness<App>| -> Vec<usize> {
        let l = h.state().viewer.as_ref().unwrap().listing.as_ref().unwrap().as_ref().ok().unwrap();
        let mut seen: Vec<_> = l.lines.iter().enumerate().filter_map(|(k, n)| Some((h.query_by_label(&format!("{}: {}", n.no?, n.text))?.rect().top(), k))).collect();
        seen.sort_by(|a, b| a.0.total_cmp(&b.0));
        seen.into_iter().map(|s| s.1).collect()
    };
    let z = |h: &Harness<App>, k: usize| h.state().viewer.as_ref().unwrap().listing.as_ref().unwrap().as_ref().ok().unwrap().lines[k].at[2];
    let low = rows(&h);
    assert!(low.len() > 5 && low.iter().all(|k| (z(&h, *k) + 5.0).abs() < 1e-6), "{low:?}");
    click(&mut h, "Sort by Z");
    h.run_steps(3);
    let high = rows(&h);
    assert!(z(&h, high[0]) == 5.0 && high.windows(2).all(|w| z(&h, w[0]) >= z(&h, w[1])));
    assert_eq!(h.state().gcode_files().unwrap(), before);
    // Filtering keeps the lines within the limits.
    click(&mut h, "Z from");
    click(&mut h, "Sort by Line");
    let all = rows(&h);
    assert!(all.iter().all(|k| !z(&h, *k).is_nan()) && all.windows(2).all(|w| w[0] < w[1]));

    // Nothing can be edited before the warning was accepted.
    let k = all[4];
    let label = |h: &Harness<App>, k: usize| { let n = &h.state().viewer.as_ref().unwrap().listing.as_ref().unwrap().as_ref().ok().unwrap().lines[k]; format!("{}: {}", n.no.unwrap(), n.text) };
    let name = label(&h, k);
    click(&mut h, &name);
    assert!(h.query_by_label("Apply").is_none());
    click(&mut h, "Edit G-code…");
    shot(&mut h, "9_warning");
    assert!(h.query_by_label("Apply").is_none());
    click(&mut h, "Edit anyway");
    assert!(h.query_by_label("Apply").is_some());
    let area = |h: &Harness<App>| h.get_by_role(egui::accesskit::Role::MultilineTextInput).focus();
    area(&h);
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.get_by_role(egui::accesskit::Role::MultilineTextInput).type_text("G0 X20 Y20 Z-9");
    h.run_steps(2);
    // An unfinished change is not lost by clicking somewhere else.
    let other = label(&h, all[2]);
    click(&mut h, &other);
    assert!(h.query_by_label("Apply or cancel the change first").is_some());
    click(&mut h, "Apply");
    h.run_steps(5);
    shot(&mut h, "9_edited");
    let after = h.state().gcode_files().expect("an edit needs no new calculation");
    let changed: Vec<_> = before[1].1.lines().zip(after[1].1.lines()).filter(|(a, b)| a != b).collect();
    assert!(changed.len() == 1 && changed[0].1.ends_with("G0 X20 Y20 Z-9"), "{changed:?}");
    assert_eq!((before[0].clone(), before[1].1.lines().count()), (after[0].clone(), after[1].1.lines().count()));
    let warned = |h: &Harness<App>| h.state().viewer.as_ref().unwrap().listing.as_ref().unwrap().as_ref().ok().unwrap().warnings.clone();
    assert!(warned(&h).iter().any(|w| w.contains("fast move")) && warned(&h).iter().any(|w| w.contains("deeper")), "{:?}", warned(&h));
    // Exporting asks again.
    click(&mut h, "Export toolpaths…");
    shot(&mut h, "9_export");
    assert!(h.query_by_label("Export anyway").is_some());
    h.query_all_by_label("Cancel").last().unwrap().click(); // the editor behind has one too
    h.run_steps(3);
    assert!(h.query_by_label("Export anyway").is_none());
    // What cannot be read is refused and changes nothing.
    assert!(h.state_mut().edit_line(1, k, Some("G77 X1")).is_err() && h.state_mut().edit_line(1, k, Some("hello")).is_err());
    assert_eq!(h.state().gcode_files().unwrap(), after);

    // The simulation follows the edited lines.
    click(&mut h, "Simulate");
    h.run_steps(5);
    let step = &h.state().player.as_ref().unwrap().steps[1];
    assert!(step.job.path.moves.iter().any(|m| (m.p[2] + 9.0).abs() < 1e-6));
    shot(&mut h, "9_simulated");

    // A later change of the toolpath blocks the export until the edits are gone.
    h.state_mut().project.ops[1].tool.feed += 50.0;
    settle(&mut h);
    assert!(h.state().gcode_files().unwrap_err().contains("has changed"));
    h.state_mut().view_gcode(1);
    h.run_steps(5);
    shot(&mut h, "9_stale");
    assert!(h.query_by_label("Edit G-code…").is_none());
    click(&mut h, "Discard all edits…");
    click(&mut h, "Discard edits");
    h.run_steps(3);
    assert!(h.state().project.ops[1].edits.is_none() && h.state().gcode_files().is_ok());

    // A long file: opening, sorting and editing must stay quick.
    if stl.is_some() {
        let t = std::time::Instant::now();
        h.state_mut().view_gcode(2);
        h.run_steps(1);
        let open = t.elapsed();
        let t = std::time::Instant::now();
        click(&mut h, "Sort by X");
        let sort = t.elapsed();
        let t = std::time::Instant::now();
        h.state_mut().edit_line(2, 1000, Some("( test )")).unwrap();
        h.run_steps(2);
        println!("long file: opening {open:?}, sorting {sort:?}, editing {:?}", t.elapsed());
        shot(&mut h, "9_long");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
