//! Kept apart from the other tests, because the language counts for the whole program.
use eframe::egui;
use egui_kittest::{Harness, kittest::{NodeT, Queryable}};
use justcnc::{app::App, lang::{GERMAN, GIVEN, Language}, project::*, tool::Tool};
use std::{collections::HashSet, path::PathBuf};

/// Every text in the code: `tr("...")` and `say!("...")`.
fn texts() -> HashSet<String> {
    let mut out = HashSet::new();
    for f in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap() {
        let s = std::fs::read_to_string(f.unwrap().path()).unwrap();
        for open in ["tr(\"", "say!(\""] {
            for (at, _) in s.match_indices(open) {
                // Skip other calls that merely end the same way, like push_str("...").
                if s[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
                    continue;
                }
                let part = &s[at + open.len()..];
                let (mut key, mut chars) = (String::new(), part.chars());
                while let Some(c) = chars.next().filter(|c| *c != '"') {
                    key.push(if c == '\\' { match chars.next().unwrap() { 'n' => '\n', c => c } } else { c });
                }
                out.insert(key);
            }
        }
    }
    // Chosen from a list first and looked up afterwards.
    out.extend(["width", "length", "thickness"].map(|w| format!("The block's {w} must be above 0")));
    out
}

#[test]
fn every_text_has_a_translation() {
    let used = texts();
    let known: HashSet<String> = GERMAN.iter().map(|p| p.0.to_string()).collect();
    assert!(used.len() > 200, "only {} texts found", used.len());
    let missing: Vec<_> = used.difference(&known).collect();
    assert!(missing.is_empty(), "not translated: {missing:?}");
    let stale: Vec<_> = known.difference(&used).collect();
    assert!(stale.is_empty(), "no longer used: {stale:?}");
    assert_eq!(known.len(), GERMAN.len(), "a text is listed twice");
    for (a, b) in GERMAN {
        assert_eq!(a.matches("{}").count(), b.matches("{}").count(), "{a}");
    }
    assert!(GIVEN.iter().all(|g| known.contains(*g)));
}

fn settle(h: &mut Harness<App>) {
    for _ in 0..1500 {
        h.step();
        if h.state().current().is_some() {
            return h.run_steps(3);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the calculation did not finish");
}

fn click(h: &mut Harness<App>, label: &str) {
    // An open window repeats the name of its button in its title.
    h.query_all_by_label(label).max_by_key(|n| n.accesskit_node().role() == egui::accesskit::Role::Button).unwrap_or_else(|| panic!("no '{label}'")).click();
    h.run_steps(3);
}

/// No English text may be left on a German screen.
fn check(h: &mut Harness<App>, name: &str) {
    settle(h);
    for (en, de) in GERMAN.iter().filter(|p| p.0 != p.1) {
        // Some words are English in one place and German in another.
        if !GERMAN.iter().any(|p| p.1 == *en) {
            assert!(h.query_all_by_label(en).next().is_none(), "{name}: '{en}' should be '{de}'");
        }
    }
    let img = h.render().unwrap();
    if let Ok(d) = std::env::var("JUSTCNC_SHOTS") {
        img.save(PathBuf::from(d).join(format!("de_{name}.png"))).unwrap();
    }
}

#[test]
fn switching_to_german_and_back() {
    let dir = std::env::temp_dir().join(format!("justcnc-lang-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let tools = dir.join("tools.json");
    let start = || {
        let t = tools.clone();
        Harness::builder().with_size([1360.0, 860.0]).wgpu().build_eframe(move |cc| App::with_tools(cc, Some(t)))
    };
    let mut h = start();
    settle(&mut h);
    let stl = std::env::var("JUSTCNC_STL").map(PathBuf::from).unwrap_or_else(|_| {
        let p = dir.join("a.stl");
        let m = justcnc::mesh::Mesh { tris: vec![[[0.0, 0.0, 0.0], [50.0, 0.0, 5.0], [0.0, 50.0, 9.0]], [[50.0, 0.0, 5.0], [50.0, 50.0, 0.0], [0.0, 50.0, 9.0]]] };
        std::fs::write(&p, m.to_stl()).unwrap();
        p
    });
    h.state_mut().load_model(&stl);
    h.state_mut().add_op(Face::Front, OpKind::Facing { depth: 1.0 });
    h.state_mut().add_op(Face::Front, OpKind::Rough { angle: 90.0, allowance: 0.5 });
    h.state_mut().project.ops[1].name = "My roughing".into();
    let own = Tool { name: "My tool".into(), ..h.state().tools[0].clone() };
    h.state_mut().tools.push(own);
    let art = h.state_mut().add_art(Face::Back, "Text", Source::Text { text: "Säntis".into(), font: "DejaVu Serif".into(), cap: 13.0 });
    h.state_mut().add_op(Face::Back, OpKind::VCarve { art, start: 0.0, max_depth: 2.0 });
    // This one cannot work, so its error message has to change language as well.
    h.state_mut().add_op(Face::Back, OpKind::Pocket { art, start: 0.0, depth: 90.0 });
    h.state_mut().project.ops[3].tool.diameter = 30.0;
    settle(&mut h);
    let english = h.state().current().unwrap().jobs[3].as_ref().err().unwrap().clone();

    click(&mut h, "Settings");
    click(&mut h, "Deutsch");
    settle(&mut h);
    assert!(h.state().project.stock.material.name == "Weichholz" && h.state().settings.materials[2].name == "Nussbaum");
    for tab in ["Materialien", "Maschine", "Allgemein"] {
        click(&mut h, tab);
        h.run_steps(5);
        check(&mut h, &format!("Einstellungen_{tab}"));
    }
    click(&mut h, "Einstellungen");
    assert_eq!(Language::now(), Language::German);
    let p = &h.state().project;
    assert_eq!([&p.ops[0].name, &p.ops[1].name, &p.ops[0].tool.name, &p.art[0].name], ["Planen", "My roughing", "Schaftfräser 6 mm", "Text"]);
    assert!(h.state().tools.iter().any(|t| t.name == "My tool") && h.state().tools[0].name == "Schaftfräser 6 mm");
    let german = h.state().current().unwrap().jobs[3].as_ref().err().unwrap().clone();
    assert!(german != english && german.contains("Werkzeug"), "{english} / {german}");
    for step in ["Einrichten", "Entwurf", "Fräsbahnen", "Simulation", "Export"] {
        click(&mut h, step);
        if step == "Einrichten" {
            click(&mut h, "Mehr");
            h.run_steps(10);
        }
        check(&mut h, step);
        if step != "Export" {
            h.state_mut().turn_to(Face::Front);
            h.run_steps(20);
            if step == "Fräsbahnen" {
                click(&mut h, "My roughing");
            }
            check(&mut h, &format!("{step}_vorne"));
            h.state_mut().turn_to(Face::Back);
            h.run_steps(20);
        }
    }
    // The options of every kind of toolpath.
    use justcnc::ops::{Area, Pattern, Side, Tabs, Way};
    let tabs = Tabs { count: 0, width: 5.0, height: 2.0 };
    for (kind, name) in [(OpKind::Finish { angle: 0.0, overrun: 0.0 }, "Schlichten"), (OpKind::Pocket { art, start: 0.0, depth: 2.0 }, "Tasche"), (OpKind::Profile { art, start: 0.0, depth: 2.0, side: Side::Outside, tabs }, "Ausschnitt")] {
        let n = h.state().project.ops.len();
        h.state_mut().add_op(if name == "Schlichten" { Face::Front } else { Face::Back }, kind);
        let how = &mut h.state_mut().project.ops[n].how;
        (how.way, how.last, how.pattern) = (Way::Climb, 0.3, Some(Pattern::Lines));
        if name == "Schlichten" {
            how.area = Area::Art(art);
        }
        check(&mut h, &format!("Optionen_{name}"));
        h.state_mut().project.ops.truncate(n);
    }
    h.state_mut().project.ops.truncate(3);
    settle(&mut h);
    let files = h.state().gcode_files().unwrap();
    assert!(files[0].0.starts_with("01_hinten_V_Gravur") && files[0].1.contains("vorne links, Z0 auf Rohteil-Oberseite"), "{} {}", files[0].0, &files[0].1[..300]);
    assert!(files.iter().all(|f| f.0.is_ascii() && f.1.is_ascii()));
    // The G-code viewer, its warning and an edited file.
    click(&mut h, "Export");
    h.query_all_by_label("G-Code ansehen").last().unwrap().click();
    h.run_steps(5);
    check(&mut h, "GCode");
    click(&mut h, "G-Code bearbeiten…");
    check(&mut h, "GCode_Warnung");
    click(&mut h, "Trotzdem bearbeiten");
    h.state_mut().edit_line(1, 20, Some("G0 X1 Y1 Z-3")).unwrap();
    h.run_steps(5);
    check(&mut h, "GCode_bearbeitet");
    click(&mut h, "Schliessen");
    click(&mut h, "Werkzeugbibliothek");
    h.run_steps(5);
    check(&mut h, "Bibliothek");
    h.state_mut().values_for = Some("Hartholz".into());
    h.run_steps(3);
    click(&mut h, "Eigene Werte für dieses Material");
    check(&mut h, "Bibliothek_Hartholz");
    click(&mut h, "Werkzeugbibliothek");
    h.state_mut().project.ops[0].tool.feed = 321.0;
    click(&mut h, "Fräsbahnen");
    check(&mut h, "Eigene_Werte");
    drop(h);

    // The choice is remembered.
    Language::English.set();
    let mut h = start();
    settle(&mut h);
    assert!(Language::now() == Language::German && h.query_by_label("Einrichten").is_some());
    click(&mut h, "Einstellungen");
    click(&mut h, "English");
    assert!(h.query_by_label("Setup").is_some() && h.state().tools[0].name == "End mill 6 mm");
    std::fs::remove_dir_all(&dir).unwrap();
}
