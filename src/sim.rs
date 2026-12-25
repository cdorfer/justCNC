use crate::{P3, grid::{EMPTY, Grid}, ops::{Kind, Path}, tool::Tool};
use rayon::prelude::*;

/// Removes everything the tool sweeps from the blank.
pub fn carve(stock: &mut Grid, path: &Path, tool: &Tool) {
    let mut at = [0.0, 0.0, path.safe];
    let segs: Vec<(P3, P3)> = path.moves.iter().map(|m| (std::mem::replace(&mut at, m.p), m.p)).collect();
    carve_segments(stock, &segs, tool);
}

pub fn carve_segments(stock: &mut Grid, moves: &[(P3, P3)], tool: &Tool) {
    let r = tool.radius();
    const N: usize = 4096;
    let lut: Vec<f32> = (0..=N).map(|k| tool.profile((k as f64 / N as f64).sqrt() * r) as f32).collect();
    let (nx, res, x0, y0) = (stock.nx, stock.res, stock.x0, stock.y0);
    let scale = N as f64 / (r * r);
    let segs: Vec<(P3, P3)> = moves.iter().filter(|(a, b)| a[2].min(b[2]) < 0.0).copied().collect();
    if segs.is_empty() {
        return;
    }
    stock.z.par_chunks_mut(nx * 8).enumerate().for_each(|(band, rows)| {
        let j0 = band * 8;
        let nrows = rows.len() / nx;
        let (ylo, yhi) = (y0 + j0 as f64 * res - r, y0 + (j0 + nrows - 1) as f64 * res + r);
        for (a, b) in &segs {
            if a[1].max(b[1]) < ylo || a[1].min(b[1]) > yhi {
                continue;
            }
            let d: P3 = std::array::from_fn(|i| b[i] - a[i]);
            let n = (d[0].hypot(d[1]) / res).ceil().max(1.0);
            // Only the part of the move that reaches this band.
            let (mut t0, mut t1) = (0.0f64, 1.0f64);
            if d[1].abs() > 1e-12 {
                let (u, v) = ((ylo - a[1]) / d[1], (yhi - a[1]) / d[1]);
                t0 = t0.max(u.min(v));
                t1 = t1.min(u.max(v));
            }
            for k in (t0 * n).floor() as usize..=(t1 * n).ceil().min(n) as usize {
                let t = k as f64 / n;
                let (cx, cy, cz) = (a[0] + d[0] * t, a[1] + d[1] * t, (a[2] + d[2] * t) as f32);
                for j in 0..nrows {
                    let dy = y0 + (j0 + j) as f64 * res - cy;
                    let half = r * r - dy * dy;
                    if half < 0.0 {
                        continue;
                    }
                    let half = half.sqrt();
                    let i0 = ((cx - half - x0) / res).ceil().max(0.0) as usize;
                    let i1 = ((cx + half - x0) / res).floor().min(nx as f64 - 1.0);
                    if i1 < i0 as f64 {
                        continue;
                    }
                    for (i, c) in rows[j * nx + i0..=j * nx + i1 as usize].iter_mut().enumerate() {
                        let dx = x0 + (i0 + i) as f64 * res - cx;
                        let z = cz + lut[(((dx * dx + dy * dy) * scale) as usize).min(N)];
                        *c = if z < *c { z } else { *c };
                    }
                }
            }
        }
    });
}

/// (deepest cut into the model, thickest material left on it), both positive, in mm.
/// Steep spots are judged against their neighbours, because one grid cell of
/// sideways error on a wall is not a gouge.
pub fn compare(stock: &Grid, model: &Grid) -> (f64, f64) {
    let (nx, ny) = (stock.nx, stock.ny);
    (0..ny)
        .into_par_iter()
        .map(|j| {
            let (mut gouge, mut left) = (0f32, 0f32);
            for i in 0..nx {
                let (mut lo, mut hi) = (f32::MAX, EMPTY);
                for b in j.saturating_sub(1)..=(j + 1).min(ny - 1) {
                    for a in i.saturating_sub(1)..=(i + 1).min(nx - 1) {
                        lo = lo.min(model.at(a, b));
                        hi = hi.max(model.at(a, b));
                    }
                }
                gouge = gouge.max(lo - stock.at(i, j));
                left = left.max(stock.at(i, j) - hi);
            }
            (gouge as f64, left as f64)
        })
        .reduce(|| (0.0, 0.0), |a, b| (a.0.max(b.0), a.1.max(b.1)))
}

/// The user's machine, as far as time estimates need it. One for the whole program, like the language.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Machine {
    /// mm/min
    pub rapid: f64,
    /// mm/s²
    pub accel: f64,
}

impl Default for Machine {
    fn default() -> Self {
        Machine { rapid: 5000.0, accel: 400.0 }
    }
}

static MACHINE: std::sync::RwLock<Machine> = std::sync::RwLock::new(Machine { rapid: 5000.0, accel: 400.0 });

impl Machine {
    pub fn now() -> Machine {
        *MACHINE.read().unwrap()
    }
    /// Values outside the possible range are pulled into it.
    pub fn set(self) {
        *MACHINE.write().unwrap() = Machine { rapid: self.rapid.clamp(100.0, 100000.0), accel: self.accel.clamp(10.0, 20000.0) };
    }
}

pub fn minutes(path: &Path, tool: &Tool) -> f64 {
    move_times(path, tool).last().copied().unwrap_or(0.0) / 60.0
}

/// Seconds from the start until each move ends, including speeding up and
/// slowing down at corners.
pub fn move_times(path: &Path, tool: &Tool) -> Vec<f64> {
    let Machine { rapid, accel } = Machine::now();
    let mut owner = vec![];
    let mut segs: Vec<([f64; 3], f64, f64)> = vec![]; // direction, length, top speed
    let mut at = [0.0, 0.0, path.safe];
    for (k, m) in path.moves.iter().enumerate() {
        let d: P3 = std::array::from_fn(|i| m.p[i] - at[i]);
        let l = d.iter().map(|v| v * v).sum::<f64>().sqrt();
        if l > 1e-9 {
            let v = match m.kind {
                Kind::Rapid => rapid,
                Kind::Plunge => tool.plunge,
                Kind::Cut => tool.feed,
            };
            segs.push((d.map(|c| c / l), l, v / 60.0));
            owner.push(k);
        }
        at = m.p;
    }
    let n = segs.len();
    let mut v = vec![0.0; n + 1]; // speed at each joint
    for i in 1..n {
        let (a, b) = (&segs[i - 1], &segs[i]);
        let cos = -(0..3).map(|k| a.0[k] * b.0[k]).sum::<f64>();
        let s = ((1.0 - cos) / 2.0).max(0.0).sqrt();
        let corner = if s > 0.99999 { f64::MAX } else { (accel * 0.02 * s / (1.0 - s)).sqrt() };
        v[i] = corner.min(a.2).min(b.2);
    }
    for i in 0..n {
        v[i + 1] = v[i + 1].min((v[i] * v[i] + 2.0 * accel * segs[i].1).sqrt());
    }
    for i in (0..n).rev() {
        v[i] = v[i].min((v[i + 1] * v[i + 1] + 2.0 * accel * segs[i].1).sqrt());
    }
    let mut out = vec![0.0; path.moves.len()];
    for (i, (_, l, top)) in segs.iter().enumerate() {
        let (a, b) = (v[i], v[i + 1]);
        let peak = ((2.0 * accel * l + a * a + b * b) / 2.0).sqrt().min(*top).max(a).max(b);
        let ramps = (2.0 * peak * peak - a * a - b * b) / (2.0 * accel);
        out[owner[i]] = (2.0 * peak - a - b) / accel + (l - ramps).max(0.0) / peak;
    }
    let mut t = 0.0;
    out.iter_mut().for_each(|o| {
        t += *o;
        *o = t;
    });
    out
}
