use crate::{mesh::Mesh, tool::Tool};
use rayon::prelude::*;

pub const EMPTY: f32 = f32::NEG_INFINITY;

/// Height map; node (i, j) sits at (x0 + i*res, y0 + j*res).
#[derive(Clone)]
pub struct Grid {
    pub nx: usize,
    pub ny: usize,
    pub res: f64,
    pub x0: f64,
    pub y0: f64,
    pub z: Vec<f32>,
}

impl Grid {
    pub fn new(x0: f64, y0: f64, w: f64, h: f64, res: f64, z: f32) -> Grid {
        let nx = (w / res).round() as usize + 1;
        let ny = (h / res).round() as usize + 1;
        Grid { nx, ny, res, x0, y0, z: vec![z; nx * ny] }
    }
    pub fn at(&self, i: usize, j: usize) -> f32 {
        self.z[j * self.nx + i]
    }

    /// Highest surface of the mesh seen from above. Triangle order does not matter.
    pub fn draw_mesh(&mut self, mesh: &Mesh) {
        self.draw(mesh, true);
    }

    /// `peaks` also lifts the nodes next to each vertex. Safe for toolpaths, but slightly rough to look at.
    pub fn draw(&mut self, mesh: &Mesh, peaks: bool) {
        let (nx, ny, res, x0, y0) = (self.nx, self.ny, self.res, self.x0, self.y0);
        const BAND: usize = 32;
        let bands = ny.div_ceil(BAND);
        let mut bins: Vec<Vec<u32>> = vec![vec![]; bands];
        for (k, t) in mesh.tris.iter().enumerate() {
            let lo = t.iter().map(|v| v[1]).fold(f32::MAX, f32::min) as f64;
            let hi = t.iter().map(|v| v[1]).fold(f32::MIN, f32::max) as f64;
            let a = ((lo - y0) / res - 0.5).floor().max(0.0) as usize;
            let b = ((hi - y0) / res + 0.5).ceil();
            if b < 0.0 || a >= ny {
                continue;
            }
            for bin in &mut bins[a / BAND..=(b as usize).min(ny - 1) / BAND] {
                bin.push(k as u32);
            }
        }
        self.z.par_chunks_mut(nx * BAND).zip(&bins).enumerate().for_each(|(band, (rows, bin))| {
            let j0 = band * BAND;
            let nrows = rows.len() / nx;
            for &k in bin {
                let v = mesh.tris[k as usize].map(|v| [(v[0] as f64 - x0) / res, (v[1] as f64 - y0) / res, v[2] as f64]);
                // Vertices go to their nearest node, so peaks between nodes are never lost.
                for p in v.iter().filter(|_| peaks) {
                    let (i, j) = (p[0].round(), p[1].round() - j0 as f64);
                    if i >= 0.0 && j >= 0.0 && (i as usize) < nx && (j as usize) < nrows {
                        let c = &mut rows[j as usize * nx + i as usize];
                        *c = c.max(p[2] as f32);
                    }
                }
                let det = (v[1][0] - v[0][0]) * (v[2][1] - v[0][1]) - (v[2][0] - v[0][0]) * (v[1][1] - v[0][1]);
                if det.abs() < 1e-12 {
                    continue;
                }
                let (dzx, dzy) = (
                    ((v[1][2] - v[0][2]) * (v[2][1] - v[0][1]) - (v[2][2] - v[0][2]) * (v[1][1] - v[0][1])) / det,
                    ((v[1][0] - v[0][0]) * (v[2][2] - v[0][2]) - (v[2][0] - v[0][0]) * (v[1][2] - v[0][2])) / det,
                );
                let (ylo, yhi) = (v[0][1].min(v[1][1]).min(v[2][1]), v[0][1].max(v[1][1]).max(v[2][1]));
                let zmax = v[0][2].max(v[1][2]).max(v[2][2]);
                let ja = (ylo - 1e-9).ceil().max(j0 as f64) as usize;
                let jb = (yhi + 1e-9).floor().min((j0 + nrows) as f64 - 1.0);
                if jb < 0.0 {
                    continue;
                }
                for j in ja..=(jb as usize).max(ja) {
                    let y = j as f64;
                    if y > yhi + 1e-9 || j >= j0 + nrows {
                        break;
                    }
                    let (mut xa, mut xb) = (f64::MAX, f64::MIN);
                    for e in 0..3 {
                        let (p, q) = (v[e], v[(e + 1) % 3]);
                        if (p[1] - y) * (q[1] - y) <= 0.0 && p[1] != q[1] {
                            let x = p[0] + (y - p[1]) / (q[1] - p[1]) * (q[0] - p[0]);
                            xa = xa.min(x);
                            xb = xb.max(x);
                        }
                    }
                    if xb < -1e-9 || xa > xb {
                        continue;
                    }
                    let ia = (xa - 1e-6).ceil().max(0.0) as usize;
                    let ib = (xb + 1e-6).floor().min(nx as f64 - 1.0);
                    if ib < 0.0 {
                        continue;
                    }
                    for i in ia..(ib as usize + 1).max(ia) {
                        let z = (v[0][2] + (i as f64 - v[0][0]) * dzx + (y - v[0][1]) * dzy).min(zmax) as f32;
                        let c = &mut rows[(j - j0) * nx + i];
                        *c = c.max(z);
                    }
                }
            }
        });
    }

    /// Lowest tip height at every node where `tool` just touches the surface.
    pub fn tip_map(&self, tool: &Tool) -> Grid {
        let k = Kernel::new(tool, self.res);
        let (nx, ny) = (self.nx, self.ny);
        let mut out = Grid { z: vec![EMPTY; nx * ny], ..*self };
        out.z.par_chunks_mut(nx).enumerate().for_each(|(j, row)| {
            for (dy, dx0, prof) in &k.rows {
                let sj = j as isize + dy;
                if sj < 0 || sj >= ny as isize {
                    continue;
                }
                let src = &self.z[sj as usize * nx..][..nx];
                for (n, &p) in prof.iter().enumerate() {
                    let dx = dx0 + n as isize;
                    let a = (-dx).max(0) as usize;
                    let b = (nx as isize - dx.max(0)).max(a as isize) as usize;
                    if a >= nx {
                        continue;
                    }
                    let s = &src[(a as isize + dx) as usize..][..b - a];
                    for (o, &h) in row[a..b].iter_mut().zip(s) {
                        let v = h - p;
                        *o = if v > *o { v } else { *o };
                    }
                }
            }
        });
        out
    }

    /// The same grid with an empty margin of at least `m` mm on every side.
    pub fn padded(&self, m: f64) -> Grid {
        let k = (m / self.res).ceil() as usize;
        let (nx, ny) = (self.nx + 2 * k, self.ny + 2 * k);
        let mut z = vec![EMPTY; nx * ny];
        for j in 0..self.ny {
            z[(j + k) * nx + k..][..self.nx].copy_from_slice(&self.z[j * self.nx..][..self.nx]);
        }
        Grid { nx, ny, res: self.res, x0: self.x0 - k as f64 * self.res, y0: self.y0 - k as f64 * self.res, z }
    }

    /// Bilinear height, clamped at the borders.
    pub fn sample(&self, x: f64, y: f64) -> f64 {
        let fx = ((x - self.x0) / self.res).clamp(0.0, self.nx as f64 - 1.0);
        let fy = ((y - self.y0) / self.res).clamp(0.0, self.ny as f64 - 1.0);
        let (i, j) = ((fx as usize).min(self.nx.saturating_sub(2)), (fy as usize).min(self.ny.saturating_sub(2)));
        let (u, v) = (fx - i as f64, fy - j as f64);
        let (i1, j1) = ((i + 1).min(self.nx - 1), (j + 1).min(self.ny - 1));
        let g = |i, j| self.at(i, j) as f64;
        (g(i, j) * (1.0 - u) + g(i1, j) * u) * (1.0 - v) + (g(i, j1) * (1.0 - u) + g(i1, j1) * u) * v
    }
}

/// Tool shape sampled on a grid: rows of (dy, first dx, heights above the tip).
pub struct Kernel {
    pub rows: Vec<(isize, isize, Vec<f32>)>,
}

impl Kernel {
    pub fn new(tool: &Tool, res: f64) -> Kernel {
        let r = tool.radius();
        let n = (r / res + 1e-9).floor() as isize;
        let rows = (-n..=n)
            .map(|dy| {
                let y = dy as f64 * res;
                let m = ((r * r - y * y).max(0.0).sqrt() / res + 1e-9).floor() as isize;
                (dy, -m, (-m..=m).map(|dx| tool.profile((dx as f64 * res).hypot(y).min(r)) as f32).collect())
            })
            .collect();
        Kernel { rows }
    }
}
