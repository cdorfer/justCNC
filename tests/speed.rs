//! cargo test --release --test speed -- --ignored --nocapture
use justcnc::{mesh::Mesh, project::*, tool::default_tools, worker};
use std::{collections::HashMap, sync::Arc, time::Instant};

#[test]
#[ignore = "a measurement, not a check"]
fn five_million_triangles() {
    let n = 1600usize;
    let v = |i: usize, j: usize| {
        let (x, y) = (i as f32 * 0.075, j as f32 * 0.075);
        [x, y, 9.0 * (x * 0.09).sin() * (y * 0.07).cos() + 1.5 * (x * 0.6).sin() * (y * 0.8).sin()]
    };
    let tris = (0..n).flat_map(|j| (0..n).flat_map(move |i| [[v(i, j), v(i + 1, j), v(i + 1, j + 1)], [v(i, j), v(i + 1, j + 1), v(i, j + 1)]])).collect();
    let stl = Mesh { tris }.to_stl();
    let t = Instant::now();
    let mesh = Arc::new(Mesh::parse(&stl).unwrap());
    println!("{} triangles, {} MB: read in {:?}", mesh.tris.len(), stl.len() / 1_000_000, t.elapsed());
    let tools = default_tools();
    let op = |name: &str, tool: usize, kind| Op::new(name, Face::Front, tools[tool].clone(), kind);
    let mut p = Project {
        models: vec![Model { path: String::new(), turns: vec![], width: 120.0, height_z: 0.0, top_gap: 1.0, center: [60.0, 60.0] }],
        ops: vec![op("f", 0, OpKind::Facing { depth: 1.0 }), op("r", 0, OpKind::Rough { angle: 90.0, allowance: 0.5 }), op("s", 2, OpKind::Finish { angle: 90.0, overrun: 0.0 })],
        ..Default::default()
    };
    let (mut cache, mut placed) = (HashMap::new(), None);
    let mut run = |p: &Project, what: &str| {
        let t = Instant::now();
        let s = worker::compute(worker::Request { project: p.clone(), meshes: vec![Some(mesh.clone())], mesh_id: 1 }, &mut cache, &mut placed);
        println!("{what}: {:?}, check {:?}", t.elapsed(), s.check);
        assert!(s.jobs.iter().all(|j| j.is_ok()));
    };
    run(&p, "everything, toolpaths and simulation");
    p.ops[2].tool.stepover = 0.15;
    run(&p, "after changing the finishing stepover");
}
