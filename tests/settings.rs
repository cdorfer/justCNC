//! Kept apart from the other tests, because the machine counts for the whole program.
use eframe::egui::accesskit::Role;
use egui_kittest::{Harness, kittest::{NodeT, Queryable}};
use justcnc::{app::{App, Tab}, project::*, settings::Settings, sim::Machine};
use std::path::PathBuf;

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
    h.query_all_by_label(label).find(|n| n.accesskit_node().role() == Role::Button).unwrap_or_else(|| panic!("no button '{label}'")).click();
    h.run_steps(4);
}

fn shot(h: &mut Harness<App>, name: &str) {
    let img = h.render().unwrap();
    if let Ok(d) = std::env::var("JUSTCNC_SHOTS") {
        img.save(PathBuf::from(d).join(format!("{name}.png"))).unwrap();
    }
}

#[test]
fn settings_are_used_and_remembered() {
    let dir = std::env::temp_dir().join(format!("justcnc-settings-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("settings.json");
    // The first version only stored the language.
    std::fs::write(&file, r#"{"language":"English"}"#).unwrap();
    let start = || {
        let t = dir.join("tools.json");
        let mut h = Harness::builder().with_size([1360.0, 860.0]).wgpu().build_eframe(move |cc| App::with_tools(cc, Some(t)));
        settle(&mut h);
        h
    };
    let disk = || serde_json::from_str::<Settings>(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let mut h = start();
    assert_eq!(h.state().settings.materials, default_materials());

    // Materials
    h.get_by_role(Role::ComboBox).click();
    h.run_steps(4);
    shot(&mut h, "9_material_choice");
    click(&mut h, "Edit materials…");
    assert_eq!(h.state().setting, Some(Tab::Materials));
    let mut m = h.state().settings.materials[0].clone();
    (m.name, m.color) = ("Pine".into(), [250, 120, 60]);
    h.state_mut().change_material(0, m.clone());
    settle(&mut h);
    assert!(h.state().project.stock.material == m, "the block must follow its material");
    shot(&mut h, "9_materials");
    click(&mut h, "+ New material");
    click(&mut h, "Duplicate");
    let names = |h: &Harness<App>| h.state().settings.materials.iter().map(|m| m.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&h)[7..], ["New material", "New material 2"]);
    click(&mut h, "Delete");
    assert_eq!(names(&h).len(), 9, "deleting asks first");
    click(&mut h, "Delete material");
    assert_eq!(names(&h).len(), 8);
    assert_eq!(disk(), h.state().settings);

    // Machine
    h.state_mut().add_op(Face::Front, OpKind::Facing { depth: 1.0 });
    settle(&mut h);
    let minutes = |h: &Harness<App>| h.state().current().unwrap().jobs[0].as_ref().unwrap().minutes;
    let quick = minutes(&h);
    click(&mut h, "Machine");
    h.state_mut().settings.machine = Machine { rapid: 1000.0, accel: 50.0 };
    h.run_steps(2);
    settle(&mut h);
    assert!(minutes(&h) > quick * 1.02, "{quick} {}", minutes(&h));
    shot(&mut h, "9_machine");

    // New projects
    h.state_mut().project.stock.width = 200.0;
    h.state_mut().project.zero[1].anchor = [2, 0];
    h.state_mut().project.post = justcnc::gcode::posts().remove(1);
    settle(&mut h);
    click(&mut h, "General");
    click(&mut h, "Use the setup of this project");
    h.run_steps(5);
    shot(&mut h, "9_general");
    drop(h);

    // Everything is back after a restart.
    Machine::default().set();
    let mut h = start();
    let p = &h.state().project;
    assert!(p.stock.width == 200.0 && p.stock.material == m && p.zero[1].anchor == [2, 0] && p.post.name == "GRBL" && p.ops.is_empty());
    assert_eq!((names(&h).len(), Machine::now().rapid), (8, 1000.0));
    click(&mut h, "Settings");
    click(&mut h, "Standard values");
    assert!(h.state().settings.start.is_none() && disk().start.is_none());
    drop(h);

    // A damaged file is kept, not overwritten.
    std::fs::write(&file, "{ broken").unwrap();
    let h = start();
    assert_eq!(h.state().settings.materials, default_materials());
    assert_eq!(std::fs::read_to_string(dir.join("settings.damaged.json")).unwrap(), "{ broken");
    std::fs::remove_dir_all(&dir).unwrap();
}
