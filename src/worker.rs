//! Recalculates everything in the background whenever the project changes.
use crate::{grid::Grid, lang::{Language, say, tr}, mesh::Mesh, ops::{Area, Kind}, project::*, sim, view::view_step};
use std::{collections::HashMap, panic::{AssertUnwindSafe, catch_unwind}, sync::{Arc, mpsc}};

pub struct Request {
    pub project: Project,
    /// One entry per model; None when its file is missing.
    pub meshes: Vec<Option<Arc<Mesh>>>,
    pub mesh_id: u64,
}

pub type JobResult = Result<Arc<Job>, String>;

pub struct Scene {
    /// The exact project these results belong to.
    pub project: Project,
    pub mesh_id: u64,
    pub placed: Option<Arc<Mesh>>,
    /// The finished front as the model wants it.
    pub shape: Option<Arc<Grid>>,
    pub jobs: Vec<JobResult>,
    /// Carved front and back.
    pub stock: [Grid; 2],
    /// (deepest gouge, most left over) against the model, once the front has 3D work.
    pub check: Option<(f64, f64)>,
    pub warnings: Vec<String>,
}

pub fn start(wake: impl Fn() + Send + 'static) -> (mpsc::Sender<Request>, mpsc::Receiver<Scene>) {
    let (tx, rx) = mpsc::channel::<Request>();
    let (out, results) = mpsc::channel();
    std::thread::spawn(move || {
        let mut cache: HashMap<String, JobResult> = HashMap::new();
        let mut placed = None;
        while let Ok(mut r) = rx.recv() {
            while let Ok(newer) = rx.try_recv() {
                r = newer; // only the latest state matters
            }
            if out.send(compute(r, &mut cache, &mut placed)).is_err() {
                return;
            }
            wake();
        }
    });
    (tx, results)
}

fn key<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

/// Least material between the front and back cuts.
fn thinnest(p: &Project, s: &[Grid; 2]) -> f64 {
    let (nx, ny) = (s[0].nx, s[0].ny);
    let mut least = f32::MAX;
    for j in 0..ny {
        for i in 0..nx {
            let back = match p.flip {
                Flip::LeftRight => s[1].at(nx - 1 - i, j),
                Flip::FrontBack => s[1].at(i, ny - 1 - j),
            };
            least = least.min(s[0].at(i, j) + back);
        }
    }
    p.stock.thickness + least as f64
}

/// The models in their places, kept until one of them or the block changes.
pub struct Placed {
    key: String,
    mesh: Arc<Mesh>,
    shape: Option<(String, Arc<Grid>)>,
}

pub fn compute(r: Request, cache: &mut HashMap<String, JobResult>, placed: &mut Option<Placed>) -> Scene {
    let p = r.project;
    let model_key = format!("{} {}", r.mesh_id, key(&p.models));
    let mesh = if r.meshes.iter().any(|m| m.is_some()) {
        if placed.as_ref().is_none_or(|c| c.key != model_key) {
            let mut all = Mesh::default();
            for (m, raw) in p.models.iter().zip(&r.meshes) {
                if let Some(raw) = raw {
                    all.tris.append(&mut m.place(raw).tris);
                }
            }
            *placed = Some(Placed { key: model_key.clone(), mesh: Arc::new(all), shape: None });
        }
        placed.as_ref().map(|c| c.mesh.clone())
    } else {
        None
    };
    let mut fresh = HashMap::new();
    let mut jobs: Vec<JobResult> = vec![];
    for op in &p.ops {
        let art = match op.kind {
            OpKind::Pocket { art, .. } | OpKind::Profile { art, .. } | OpKind::VCarve { art, .. } => p.art.get(art),
            _ => None,
        };
        let within = if let Area::Art(k) = op.how.area { p.art.get(k) } else { None };
        let k = key(&(Language::now(), sim::Machine::now(), [p.stock.width, p.stock.height, p.stock.thickness, p.stock.safe], p.thickness_at(op.face), (&op.kind, &op.how), &op.tool, op.face, (art, within), op.kind.needs_model().then_some(&model_key)));
        let job = cache.get(&k).cloned().unwrap_or_else(|| {
            catch_unwind(AssertUnwindSafe(|| p.calculate(op, mesh.as_deref()).map(Arc::new)))
                .unwrap_or_else(|_| Err(tr("This shape could not be calculated. Please simplify it slightly.").into()))
        });
        fresh.insert(k, job.clone());
        jobs.push(job);
    }
    *cache = fresh;

    let ok = p.stock.width > 0.0 && p.stock.height > 0.0;
    let shape = placed.as_mut().filter(|_| ok && mesh.is_some()).map(|c| {
        let k = key(&(p.stock.width, p.stock.height, p.thickness_at(Face::Front)));
        if c.shape.as_ref().is_none_or(|s| s.0 != k) {
            c.shape = Some((k, Arc::new(p.preview(&c.mesh, view_step(&p.stock)))));
        }
        c.shape.as_ref().unwrap().1.clone()
    });
    let area = if ok { p.stock.width * p.stock.height } else { 1.0 };
    let res = 0.1f64.max((area / 2.5e6).sqrt());
    let blank = || if ok { p.blank(res, 0.0) } else { Grid::new(0.0, 0.0, 1.0, 1.0, 1.0, 0.0) };
    let mut stock = [blank(), blank()];
    let mut warnings = vec![];
    // The block without cut-outs, to see what is left between front and back.
    let mut core = p.ops.iter().any(|o| matches!(o.kind, OpKind::Profile { .. })).then(|| stock.clone());
    for (op, job) in p.ops.iter().zip(&jobs) {
        let Ok(job) = job else { continue };
        let f = usize::from(op.face == Face::Back);
        let before = stock[f].z.clone();
        sim::carve(&mut stock[f], &job.path, &op.tool);
        // How much this tool takes off in one go.
        let bite = before.iter().zip(&stock[f].z).map(|(a, b)| a - b).fold(0.0, f32::max) as f64;
        if matches!(op.kind, OpKind::Finish { .. }) && bite > op.tool.diameter * 2.5 {
            warnings.push(say!("{} meets up to {} mm of material in tight spots with a {} mm tool", op.name, format!("{bite:.1}"), op.tool.diameter));
        }
        // A start depth promises that everything above it is gone.
        let top = before.iter().zip(&stock[f].z).filter(|(a, b)| *a - *b > 0.02).map(|(a, _)| *a).fold(f32::MIN, f32::max) as f64;
        let over = top + op.start();
        if op.start() > 0.0 && over > 0.1 {
            warnings.push(say!("{} starts at a depth of {} mm, but up to {} mm of material above that is still there", op.name, op.start(), format!("{over:.1}")));
        }
        if let (Some(c), false) = (&mut core, matches!(op.kind, OpKind::Profile { .. })) {
            sim::carve(&mut c[f], &job.path, &op.tool);
        }
        if job.path.moves.iter().any(|m| m.kind != Kind::Rapid && m.p.iter().take(2).any(|v| *v < -op.tool.diameter)) {
            warnings.push(say!("{} runs well outside the block", op.name));
        }
    }
    let both = [Face::Front, Face::Back].iter().all(|f| p.ops.iter().zip(&jobs).any(|(o, j)| o.face == *f && j.is_ok()));
    if both && ok {
        let left = thinnest(&p, core.as_ref().unwrap_or(&stock));
        if left <= 0.0 {
            warnings.push(tr("Front and back cuts meet inside the block").into());
        } else if left < 2.0 {
            warnings.push(say!("Only {} mm of material is left between front and back", format!("{left:.1}")));
        }
    }
    if let Some(m) = &mesh {
        let lo = m.bounds().0[2];
        let thick = p.thickness_at(Face::Front);
        if lo < -thick - 1e-3 {
            warnings.push(say!("The model is {} mm thicker than the block", format!("{:.1}", -lo - thick)));
        }
    }
    if let Some((lo, hi)) = mesh.as_ref().map(|m| m.bounds()) {
        let e = 0.01;
        if lo[0] < -e || lo[1] < -e || hi[0] > p.stock.width + e || hi[1] > p.stock.height + e {
            warnings.push(tr("The model reaches past the sides of the block").into());
        }
    }
    let finished = p.ops.iter().zip(&jobs).any(|(o, j)| j.is_ok() && matches!(o.kind, OpKind::Finish { .. }));
    let check = mesh.as_ref().filter(|_| ok && finished).map(|m| sim::compare(&stock[0], &p.surface(m, res)));
    Scene { project: p, mesh_id: r.mesh_id, placed: mesh, shape, jobs, stock, check, warnings }
}
