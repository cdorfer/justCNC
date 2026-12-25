use crate::{P3, lang::{say, tr}};
use rayon::prelude::*;

pub type Tri = [[f32; 3]; 3];

#[derive(Clone, Default)]
pub struct Mesh {
    pub tris: Vec<Tri>,
}

impl Mesh {
    pub fn load(path: &std::path::Path) -> Result<Mesh, String> {
        let data = std::fs::read(path).map_err(|e| say!("Could not read {}: {}", path.display(), e))?;
        Self::parse(&data)
    }

    pub fn parse(d: &[u8]) -> Result<Mesh, String> {
        // The size check, not the word "solid", decides: many binary files start with "solid" too.
        if d.len() >= 84 {
            let n = u32::from_le_bytes(d[80..84].try_into().unwrap()) as usize;
            if n > 0 && n.checked_mul(50).and_then(|b| b.checked_add(84)).is_some_and(|b| b <= d.len()) {
                let tris: Vec<Tri> = d[84..84 + n * 50]
                    .par_chunks_exact(50)
                    .map(|c| {
                        let f = |i: usize| f32::from_le_bytes(c[i..i + 4].try_into().unwrap());
                        std::array::from_fn(|v| std::array::from_fn(|a| f(12 + v * 12 + a * 4)))
                    })
                    .collect();
                return Self::checked(tris);
            }
        }
        let text = String::from_utf8_lossy(d);
        if !text.trim_start().starts_with("solid") {
            return Err(tr("This is not a valid STL file, or it is cut short").into());
        }
        let (mut tris, mut cur) = (vec![], vec![]);
        let mut it = text.split_ascii_whitespace();
        while let Some(w) = it.next() {
            if w == "vertex" {
                let mut v = [0f32; 3];
                for a in &mut v {
                    *a = it.next().and_then(|s| s.parse().ok()).ok_or(tr("Broken vertex in the STL file"))?;
                }
                cur.push(v);
                if cur.len() == 3 {
                    tris.push([cur[0], cur[1], cur[2]]);
                    cur.clear();
                }
            }
        }
        Self::checked(tris)
    }

    fn checked(tris: Vec<Tri>) -> Result<Mesh, String> {
        if tris.is_empty() {
            return Err(tr("The STL file has no triangles").into());
        }
        if tris.par_iter().any(|t| t.iter().flatten().any(|v| !v.is_finite())) {
            return Err(tr("The STL file contains invalid coordinates").into());
        }
        Ok(Mesh { tris })
    }

    pub fn to_stl(&self) -> Vec<u8> {
        let mut o = vec![0u8; 80];
        o.extend((self.tris.len() as u32).to_le_bytes());
        for t in &self.tris {
            o.extend([0u8; 12]);
            t.iter().flatten().for_each(|v| o.extend(v.to_le_bytes()));
            o.extend([0u8; 2]);
        }
        o
    }

    pub fn bounds(&self) -> (P3, P3) {
        let id = || ([f64::MAX; 3], [f64::MIN; 3]);
        self.tris
            .par_iter()
            .fold(id, |(mut lo, mut hi), t| {
                for v in t {
                    for a in 0..3 {
                        lo[a] = lo[a].min(v[a] as f64);
                        hi[a] = hi[a].max(v[a] as f64);
                    }
                }
                (lo, hi)
            })
            .reduce(id, |a, b| (std::array::from_fn(|i| a.0[i].min(b.0[i])), std::array::from_fn(|i| a.1[i].max(b.1[i]))))
    }

    pub fn map(&self, f: impl Fn(P3) -> P3 + Sync) -> Mesh {
        Mesh { tris: self.tris.par_iter().map(|t| t.map(|v| f(v.map(|c| c as f64)).map(|c| c as f32))).collect() }
    }

    /// Quarter turn around axis 0, 1 or 2.
    pub fn quarter_turn(&self, axis: usize) -> Mesh {
        self.map(|p| {
            let (b, c) = ((axis + 1) % 3, (axis + 2) % 3);
            let mut q = p;
            q[b] = -p[c];
            q[c] = p[b];
            q
        })
    }
}
