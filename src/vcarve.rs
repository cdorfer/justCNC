//! V-carving along the medial axis: the bit follows the middle of each stroke and
//! sinks until its cone touches both sides, so it rises into sharp corners.
use crate::{P2, P3, lang::say, vector::{Region, contains}};
use boostvoronoi::prelude::*;
use std::collections::HashMap;

const SCALE: f64 = 2000.0; // half-micron integer grid
/// Skip branches into corners blunter than this; they come from flattened curves.
const MIN_CONTACT_ANGLE: f64 = 35.0;

/// Centre lines as (x, y, distance to the outline), one list per connected group.
/// Groups are single walks that retrace grooves instead of lifting.
pub fn medial_walks(regions: &[Region]) -> Result<Vec<Vec<P3>>, String> {
    let mut segs: Vec<[[i32; 2]; 2]> = vec![];
    for c in regions.iter().flatten() {
        let mut q: Vec<[i32; 2]> = c.iter().map(|p| p.map(|v| (v * SCALE).round() as i32)).collect();
        q.dedup();
        while q.len() > 1 && q.first() == q.last() {
            q.pop();
        }
        if q.len() > 2 {
            segs.extend((0..q.len()).map(|i| [q[i], q[(i + 1) % q.len()]]));
        }
    }
    if segs.is_empty() {
        return Ok(vec![]);
    }
    let err = |e| say!("V-carve geometry problem: {}", format!("{e:?}"));
    let lines: Vec<Line<i32>> = segs.iter().map(|s| Line::new(s[0].into(), s[1].into())).collect();
    let d = Builder::<i32>::default().with_segments(lines.iter()).map_err(err)?.build().map_err(err)?;

    let f = |p: [i32; 2]| p.map(|v| v as f64);
    let mut graph: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut edges: Vec<(usize, usize, Vec<P3>)> = vec![];
    for e in d.edges() {
        let id = e.id();
        let tw = d.edge_get_twin(id).map_err(err)?;
        if !e.is_primary() || id.usize() > tw.usize() {
            continue;
        }
        let (Some(a), Some(b)) = (d.edge_get_vertex0(id).map_err(err)?, d.edge_get_vertex1(id).map_err(err)?) else { continue };
        let (va, vb) = (d.vertex(a).map_err(err)?, d.vertex(b).map_err(err)?);
        let (pa, pb) = ([va.x(), va.y()], [vb.x(), vb.y()]);
        let site = |e| -> Result<(P2, P2), String> {
            let c = d.cell(d.edge_get_cell(e).map_err(err)?).map_err(err)?;
            let s = segs[c.source_index().usize()];
            Ok(if c.contains_segment() {
                (f(s[0]), f(s[1]))
            } else if c.contains_segment_startpoint() {
                (f(s[0]), f(s[0]))
            } else {
                (f(s[1]), f(s[1]))
            })
        };
        let (s1, s2) = (site(id)?, site(tw)?);
        let mid = [(pa[0] + pb[0]) / 2.0, (pa[1] + pb[1]) / 2.0];
        let (c1, c2) = (closest(s1, mid), closest(s2, mid));
        let (u, v) = ([c1[0] - mid[0], c1[1] - mid[1]], [c2[0] - mid[0], c2[1] - mid[1]]);
        let ang = (u[0] * v[1] - u[1] * v[0]).atan2(u[0] * v[0] + u[1] * v[1]).abs().to_degrees();
        if ang < MIN_CONTACT_ANGLE || !contains(regions, mid.map(|v| v / SCALE)) {
            continue;
        }
        let is_pt = |s: (P2, P2)| s.0 == s.1;
        let len = (pb[0] - pa[0]).hypot(pb[1] - pa[1]);
        let n = if is_pt(s1) || is_pt(s2) { (len / SCALE / 0.1).ceil().clamp(1.0, 500.0) as usize } else { 1 };
        let pts = (0..=n)
            .map(|k| {
                let t = k as f64 / n as f64;
                let mut p = [pa[0] + (pb[0] - pa[0]) * t, pa[1] + (pb[1] - pa[1]) * t];
                if k > 0 && k < n && is_pt(s1) != is_pt(s2) {
                    let (seg, pt) = if is_pt(s1) { (s2, s1.0) } else { (s1, s2.0) };
                    p = on_parabola(seg, pt, p);
                }
                let c = closest(s1, p);
                [p[0] / SCALE, p[1] / SCALE, (p[0] - c[0]).hypot(p[1] - c[1]) / SCALE]
            })
            .collect();
        graph.entry(a.usize()).or_default().push(edges.len());
        graph.entry(b.usize()).or_default().push(edges.len());
        edges.push((a.usize(), b.usize(), pts));
    }

    // Depth-first walk over every group, starting at a dead end where there is one.
    let mut used = vec![false; edges.len()];
    let length = |k: usize| edges[k].2.windows(2).map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1])).sum::<f64>();
    let mut nodes: Vec<usize> = graph.keys().copied().collect();
    nodes.sort_by_key(|n| (graph[n].len() != 1, *n));
    let mut walks = vec![];
    for start in nodes {
        if graph[&start].iter().all(|&e| used[e]) {
            continue;
        }
        let (mut walk, mut useful): (Vec<P3>, usize) = (vec![], 0);
        let mut stack: Vec<(usize, Option<usize>)> = vec![(start, None)];
        let push = |walk: &mut Vec<P3>, k: usize, from: usize| {
            let (a, _, pts) = &edges[k];
            let skip = usize::from(!walk.is_empty());
            if *a == from { walk.extend(pts.iter().skip(skip)) } else { walk.extend(pts.iter().rev().skip(skip)) }
        };
        while let Some(&(node, via)) = stack.last() {
            let next = graph[&node].iter().copied().filter(|&e| !used[e]).min_by(|&a, &b| length(a).total_cmp(&length(b)));
            if let Some(k) = next {
                used[k] = true;
                push(&mut walk, k, node);
                useful = walk.len();
                stack.push((if edges[k].0 == node { edges[k].1 } else { edges[k].0 }, Some(k)));
            } else {
                stack.pop();
                if let Some(k) = via {
                    push(&mut walk, k, node);
                }
            }
        }
        walk.truncate(useful);
        walks.push(walk);
    }
    Ok(walks)
}

fn closest((a, b): (P2, P2), p: P2) -> P2 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let l = d[0] * d[0] + d[1] * d[1];
    if l == 0.0 {
        return a;
    }
    let t = (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l).clamp(0.0, 1.0);
    [a[0] + d[0] * t, a[1] + d[1] * t]
}

/// Point with the same foot on `seg` as `p`, equally far from `seg` and `pt`.
fn on_parabola(seg: (P2, P2), pt: P2, p: P2) -> P2 {
    let d = [seg.1[0] - seg.0[0], seg.1[1] - seg.0[1]];
    let l = d[0].hypot(d[1]);
    let (t, n) = ([d[0] / l, d[1] / l], [-d[1] / l, d[0] / l]);
    let local = |q: P2| {
        let v = [q[0] - seg.0[0], q[1] - seg.0[1]];
        [v[0] * t[0] + v[1] * t[1], v[0] * n[0] + v[1] * n[1]]
    };
    let (f, q) = (local(pt), local(p));
    if f[1].abs() < 1e-9 {
        return p;
    }
    let y = ((q[0] - f[0]).powi(2) + f[1] * f[1]) / (2.0 * f[1]);
    [seg.0[0] + q[0] * t[0] + y * n[0], seg.0[1] + q[0] * t[1] + y * n[1]]
}
