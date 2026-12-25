use crate::{P2, P3, grid::Grid, lang::tr, sim::Machine, tool::{Shape, Tool}, vcarve, vector::{self, Region}};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Rapid,
    Plunge,
    Cut,
}

#[derive(Clone, Copy, Debug)]
pub struct Move {
    pub p: P3,
    pub kind: Kind,
}

/// Starts at X0 Y0 at the safe height.
#[derive(Clone, Default)]
pub struct Path {
    pub moves: Vec<Move>,
    pub safe: f64,
}

impl Path {
    pub fn new(safe: f64) -> Path {
        Path { moves: vec![], safe }
    }
    pub fn last(&self) -> P3 {
        self.moves.last().map_or([0.0, 0.0, self.safe], |m| m.p)
    }
    fn go(&mut self, p: P3, kind: Kind) {
        if self.last() != p {
            self.moves.push(Move { p, kind });
        }
    }
    pub fn cut(&mut self, p: P3) {
        self.go(p, Kind::Cut);
    }
    pub fn lift(&mut self) {
        let l = self.last();
        self.go([l[0], l[1], self.safe], Kind::Rapid);
    }
    /// Goes to a point in material that may reach up to the block top.
    pub fn enter(&mut self, p: P3) {
        self.enter_from(p, 0.0);
    }
    /// The same when everything above `top` is known to be cleared at this spot:
    /// fast down to just above it, then plunge.
    pub fn enter_from(&mut self, p: P3, top: f64) {
        let l = self.last();
        if !self.moves.is_empty() && dist([l[0], l[1]], [p[0], p[1]]) < 1e-9 && l[2] < self.safe && p[2] <= l[2] {
            return self.go(p, Kind::Plunge); // straight on down
        }
        self.lift();
        self.go([p[0], p[1], self.safe], Kind::Rapid);
        self.drop_to(p, top);
    }
    fn drop_to(&mut self, p: P3, top: f64) {
        let z = (top.max(p[2]) + CLEAR).min(self.last()[2]);
        self.go([p[0], p[1], z], Kind::Rapid);
        self.go(p, Kind::Plunge);
    }
}

/// Distance kept from material when moving fast or crossing cleared areas.
const CLEAR: f64 = 1.0;

fn dist(a: P2, b: P2) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Drops points that lie within `tol` of the straight line between kept ones.
pub fn simplify(p: &[P3], tol: f64) -> Vec<P3> {
    if p.len() < 3 {
        return p.to_vec();
    }
    let mut keep = vec![false; p.len()];
    keep[0] = true;
    keep[p.len() - 1] = true;
    let mut stack = vec![(0, p.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        let d: P3 = std::array::from_fn(|i| p[b][i] - p[a][i]);
        let l = d.iter().map(|v| v * v).sum::<f64>();
        let (mut worst, mut at) = (tol * tol, 0);
        for (k, q) in p.iter().enumerate().take(b).skip(a + 1) {
            let v: P3 = std::array::from_fn(|i| q[i] - p[a][i]);
            let t = if l > 0.0 { ((0..3).map(|i| v[i] * d[i]).sum::<f64>() / l).clamp(0.0, 1.0) } else { 0.0 };
            let e = (0..3).map(|i| (v[i] - d[i] * t).powi(2)).sum::<f64>();
            if e > worst {
                (worst, at) = (e, k);
            }
        }
        if at > 0 {
            keep[at] = true;
            stack.push((a, at));
            stack.push((at, b));
        }
    }
    p.iter().zip(keep).filter(|(_, k)| *k).map(|(p, _)| *p).collect()
}

/// Parallel lines over [0,w] x [0,h], both edges included, alternating direction.
fn raster(w: f64, h: f64, step: f64, angle: f64) -> Vec<[P2; 2]> {
    let (s, c) = angle.to_radians().sin_cos();
    let (d, n) = ([c, s], [-s, c]);
    let proj = [[0.0, 0.0], [w, 0.0], [0.0, h], [w, h]].map(|p| p[0] * n[0] + p[1] * n[1]);
    let (lo, hi) = (proj.iter().copied().fold(f64::MAX, f64::min), proj.iter().copied().fold(f64::MIN, f64::max));
    let count = ((hi - lo) / step - 1e-9).ceil().max(1.0) as usize;
    let mut out: Vec<[P2; 2]> = vec![];
    for k in 0..=count {
        let o = lo + (hi - lo) * k as f64 / count as f64;
        let (mut a, mut b) = (f64::MIN, f64::MAX);
        for (ax, size) in [(0, w), (1, h)] {
            if d[ax].abs() < 1e-9 {
                continue;
            }
            let (t0, t1) = ((0.0 - o * n[ax]) / d[ax], (size - o * n[ax]) / d[ax]);
            a = a.max(t0.min(t1));
            b = b.min(t0.max(t1));
        }
        if b - a < 1e-6 {
            continue;
        }
        let at = |t: f64| [(o * n[0] + t * d[0]).clamp(0.0, w), (o * n[1] + t * d[1]).clamp(0.0, h)];
        out.push(if out.len() % 2 == 0 { [at(a), at(b)] } else { [at(b), at(a)] });
    }
    out
}

/// Samples from a to b, both included.
fn along(a: P2, b: P2, step: f64) -> impl Iterator<Item = P2> {
    let n = (dist(a, b) / step).ceil().max(1.0) as usize;
    (0..=n).map(move |k| {
        let t = k as f64 / n as f64;
        [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
    })
}

fn levels(start: f64, end: f64, step: f64) -> Vec<f64> {
    let n = ((start - end) / step - 1e-6).ceil().max(1.0) as usize;
    (1..=n).map(|k| if k == n { end } else { start - step * k as f64 }).collect()
}

/// How the tool moves over an area.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Pattern {
    Lines,
    /// Lines, and then again at a right angle.
    Cross,
    /// Along the outline of the area, from the outside to the middle.
    RingsIn,
    RingsOut,
}

/// Which way the tool cuts, for a spindle that turns clockwise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Way {
    #[default]
    Both,
    /// Uncut material on the right.
    Climb,
    Conventional,
}

/// Where a 3D toolpath works.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Area {
    #[default]
    Block,
    Model,
    /// The middle of the tool stays inside this artwork.
    Art(usize),
}

/// Options that work with several kinds of toolpaths. Each kind uses the ones that make sense for it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct How {
    /// None is the usual pattern: lines, and for pockets rings in the shortest order.
    pub pattern: Option<Pattern>,
    pub way: Way,
    /// Direction of the lines where the kind of toolpath has none itself.
    pub angle: f64,
    pub area: Area,
    /// Everything above this depth has already been removed.
    pub start: f64,
    /// Never deeper than this; 0 for no limit.
    pub limit: f64,
    /// Material left on the walls or on the surface.
    pub leave: f64,
    /// Thickness kept for one last pass along the walls; 0 for none.
    pub last: f64,
    /// Angle for going into the material; 0 for straight down, or automatic for cut-outs.
    pub ramp: f64,
}

impl Default for How {
    fn default() -> Self {
        How { pattern: None, way: Way::Both, angle: 90.0, area: Area::Block, start: 0.0, limit: 0.0, leave: 0.0, last: 0.0, ramp: 0.0 }
    }
}

impl How {
    pub fn usual(&self) -> bool {
        *self == How::default()
    }
    /// Values from a file may be anything.
    pub fn checked(mut self) -> How {
        for v in [&mut self.start, &mut self.limit, &mut self.leave, &mut self.last, &mut self.ramp] {
            *v = if v.is_finite() { v.max(0.0) } else { 0.0 };
        }
        self.ramp = self.ramp.min(60.0);
        self
    }
    fn floor(&self) -> f64 {
        if self.limit > 0.0 { -self.limit } else { f64::MIN }
    }
}

/// One line or ring to follow. Rings end where they start.
struct Stroke {
    pts: Vec<P2>,
    ring: bool,
}

/// Lines or rings that cover `area`, or the whole rectangle from `lo` if there is none.
fn strokes(lo: P2, size: P2, area: Option<&[Region]>, step: f64, angle: f64, pattern: Pattern, way: Way) -> Vec<Stroke> {
    if pattern == Pattern::Cross {
        let mut all = strokes(lo, size, area, step, angle, Pattern::Lines, way);
        all.extend(strokes(lo, size, area, step, angle + 90.0, Pattern::Lines, way));
        return all;
    }
    if pattern == Pattern::Lines {
        let (s, c) = angle.to_radians().sin_cos();
        let mut out = vec![];
        for mut l in raster(size[0], size[1], step, angle) {
            // The lines advance to the left of their direction, so that is where uncut material is.
            let forward = (l[1][0] - l[0][0]) * c + (l[1][1] - l[0][1]) * s > 0.0;
            if way != Way::Both && forward == (way == Way::Climb) {
                l.reverse();
            }
            let l = l.map(|p| [p[0] + lo[0], p[1] + lo[1]]);
            let parts = area.map_or(vec![l], |a| vector::clip(a, l[0], l[1]));
            out.extend(parts.into_iter().map(|p| Stroke { pts: p.to_vec(), ring: false }));
        }
        return out;
    }
    let whole = [vector::rect(lo[0], lo[1], size[0], size[1])];
    let area = area.unwrap_or(&whole);
    let Some((a, b)) = vector::bounds(area) else { return vec![] };
    // Spread the rings evenly up to the innermost point, so nothing is left in the middle.
    let (mut deep, mut out) = (0.0, (b[0] - a[0]).min(b[1] - a[1]) / 2.0 + 0.01);
    for _ in 0..24 {
        let m = (deep + out) / 2.0;
        if vector::offset(area, -m).is_empty() { out = m } else { deep = m }
    }
    let n = (deep / step - 1e-6).ceil().max(1.0) as usize;
    let mut rings: Vec<Vec<P2>> = (0..=n).into_par_iter().flat_map_iter(|k| vector::offset(area, -deep * (k as f64 / n as f64).min(0.9995)).concat()).collect();
    if pattern == Pattern::RingsOut {
        rings.reverse();
    }
    // Rings run with their inside on the left: uncut material when going inwards.
    let turn = matches!((pattern, way), (Pattern::RingsIn, Way::Climb) | (Pattern::RingsOut, Way::Conventional));
    let mut at = lo;
    rings.into_iter().map(|mut r| {
        if turn {
            r.reverse();
        }
        let mut pts = start_near(&r, at);
        at = pts[0];
        pts.push(at);
        Stroke { pts, ring: true }
    }).collect()
}

/// Samples of a whole stroke.
fn trail(pts: &[P2], step: f64) -> Vec<P2> {
    let mut out = vec![pts[0]];
    for w in pts.windows(2) {
        out.extend(along(w[0], w[1], step).skip(1));
    }
    out
}

/// Goes down along the start of a stroke, back and forth, and ends at its first point at full depth.
/// The tool has to stand there at the height `top`.
fn ramp_in(p: &mut Path, stroke: &[P3], top: f64, angle: f64, reach: f64) {
    let mut pts: Vec<(P3, f64)> = vec![(stroke[0], 0.0)];
    'all: for w in stroke.windows(2) {
        let len = dist([w[0][0], w[0][1]], [w[1][0], w[1][1]]);
        let from = pts.last().unwrap().1;
        let m = (len / 0.5).ceil().max(1.0) as usize;
        for k in 1..=m {
            let t = k as f64 / m as f64;
            pts.push((std::array::from_fn(|i| w[0][i] + (w[1][i] - w[0][i]) * t), from + len * t));
            if from + len * t >= reach {
                break 'all;
            }
        }
    }
    let len = pts.last().unwrap().1;
    let drop = top - pts.iter().map(|q| q.0[2]).fold(f64::MAX, f64::min);
    if len > 0.5 && drop > 1e-6 {
        let laps = ((drop / angle.to_radians().tan() / len / 2.0).ceil().max(1.0) * 2.0) as usize;
        let mut done = 0.0;
        for lap in 0..laps {
            let mut before = if lap % 2 == 0 { 0.0 } else { len };
            let mut one = vec![p.last()];
            for i in 0..pts.len() {
                let (q, s) = if lap % 2 == 0 { pts[i] } else { pts[pts.len() - 1 - i] };
                done += (s - before).abs();
                before = s;
                one.push([q[0], q[1], q[2].max(top - drop * done / (laps as f64 * len))]);
            }
            simplify(&one, 0.002).iter().for_each(|q| p.cut(*q));
        }
    }
    p.go(stroke[0], Kind::Plunge);
}

pub fn facing(w: f64, h: f64, tool: &Tool, depth: f64, how: &How, safe: f64) -> Path {
    let mut p = Path::new(safe);
    let o = tool.radius() * 0.8; // run past the edges so no rim is left
    let pattern = how.pattern.unwrap_or(Pattern::Lines);
    // The corners of rings are further apart than their sides.
    let step = if pattern == Pattern::Lines { tool.stepover } else { tool.stepover.min(tool.radius() * 1.3) };
    let all = strokes([-o, -o], [w + 2.0 * o, h + 2.0 * o], None, step, how.angle, pattern, how.way);
    let mut top = 0.0;
    for z in levels(-how.start, -how.start - depth, tool.stepdown) {
        for (k, s) in all.iter().enumerate() {
            let q = |a: P2| [a[0], a[1], z];
            if k == 0 || (how.way != Way::Both && !s.ring) { p.enter_from(q(s.pts[0]), top) } else { p.cut(q(s.pts[0])) }
            s.pts[1..].iter().for_each(|a| p.cut(q(*a)));
        }
        top = z;
    }
    p.lift();
    p
}

/// `tip` holds the lowest safe tip heights for this tool over the blank. With an `area` the tool stays inside it.
#[allow(clippy::too_many_arguments)]
pub fn finish(w: f64, h: f64, over: f64, area: Option<&[Region]>, tip: &Grid, tool: &Tool, angle: f64, how: &How, tol: f64, safe: f64) -> Path {
    let z = |q: P2| [q[0], q[1], (tip.sample(q[0], q[1]) + how.leave).max(how.floor()).min(0.0)];
    let lines = strokes([-over, -over], [w + 2.0 * over, h + 2.0 * over], area, tool.stepover, angle, how.pattern.unwrap_or(Pattern::Lines), how.way);
    let room = area.map(|a| vector::offset(a, 0.02));
    let inside = |a: P2, b: P2| room.as_ref().is_none_or(|r| along(a, b, 0.25).all(|q| vector::contains(r, q)));
    let near = (tool.stepover * 3.0).max(15.0);
    // How to get to each line: along the surface from this point, after a lift if it is not where the last one ended.
    let from = |k: usize| -> Option<(P2, bool)> {
        let (a, b) = (lines.get(k.checked_sub(1)?)?, lines[k].pts[0]);
        let end = a.pts[a.pts.len() - 1];
        if how.way == Way::Both || lines[k].ring {
            (inside(end, b) && (area.is_none() || dist(end, b) <= near)).then_some((end, false))
        } else {
            // One way: come down where the last line started, which is already cut.
            (dist(a.pts[0], b) <= near && inside(a.pts[0], b)).then_some((a.pts[0], true))
        }
    };
    let cuts: Vec<(bool, Vec<P3>)> = (0..lines.len())
        .into_par_iter()
        .map(|k| {
            let link = from(k);
            let mut pts: Vec<P3> = link.into_iter().flat_map(|l| along(l.0, lines[k].pts[0], tip.res)).map(z).collect();
            pts = simplify(&pts, tol);
            pts.extend(simplify(&trail(&lines[k].pts, tip.res).into_iter().map(z).collect::<Vec<_>>(), tol));
            (link.is_some(), pts)
        })
        .collect();
    let mut p = Path::new(safe);
    for (linked, c) in &cuts {
        if p.moves.is_empty() || !linked {
            p.enter(c[0]);
        } else if dist([p.last()[0], p.last()[1]], [c[0][0], c[0][1]]) > 1e-6 {
            p.enter_from(c[0], c[0][2]);
        }
        c.iter().for_each(|q| p.cut(*q));
    }
    p.lift();
    p
}

/// Clears in Z levels, following the relief wherever it is above the current level.
#[allow(clippy::too_many_arguments)]
pub fn rough(w: f64, h: f64, area: Option<&[Region]>, tip: &Grid, tool: &Tool, angle: f64, allowance: f64, how: &How, tol: f64, safe: f64) -> Path {
    let surf = |q: P2| (tip.sample(q[0], q[1]) + allowance).min(0.0);
    let deepest = (tip.z.iter().copied().fold(f32::MAX, f32::min) as f64 + allowance).max(how.floor());
    let pattern = how.pattern.unwrap_or(Pattern::Lines);
    let rings = matches!(pattern, Pattern::RingsIn | Pattern::RingsOut);
    let step = if rings { tool.stepover.min(tool.radius() * 1.3) } else { tool.stepover };
    let turned = |a: f64, q: Pattern| strokes([0.0; 2], [w, h], area, step, a, q, how.way);
    let sets = if pattern == Pattern::Cross { vec![turned(angle, Pattern::Lines), turned(angle + 90.0, Pattern::Lines)] } else { vec![turned(angle, pattern)] };
    // Lines in both directions are cut in the shortest order, everything else in its own.
    let free = !rings && how.way == Way::Both;
    let mut p = Path::new(safe);
    if deepest >= -how.start - 1e-6 {
        return p;
    }
    let room = area.map(|a| vector::offset(a, 0.02));
    let mut above = -how.start;
    // Height above which there is surely nothing left where this toolpath has been.
    let mut clear = 0.0;
    for (n, level) in levels(-how.start, deepest, tool.stepdown).into_iter().enumerate() {
        let at = |q: P2| [q[0], q[1], surf(q).max(level)];
        let mut left: Vec<(usize, Vec<P3>)> = sets[n % sets.len()]
            .par_iter()
            .enumerate()
            .flat_map_iter(|(k, l)| {
                let (mut out, mut cur): (Vec<(usize, Vec<P3>)>, Vec<P3>) = (vec![], vec![]);
                for q in trail(&l.pts, tip.res) {
                    let a = at(q);
                    if a[2] < above - 0.01 {
                        cur.push(a);
                    } else if !cur.is_empty() {
                        out.push((k, std::mem::take(&mut cur)));
                    }
                }
                if !cur.is_empty() {
                    out.push((k, cur));
                }
                out
            })
            .collect();
        let mut first = true;
        while !left.is_empty() {
            // Nearest end of any run that is left; runs can be cut either way.
            let a = p.last();
            let a2 = [a[0], a[1]];
            let far = |q: &P3| dist(a2, [q[0], q[1]]);
            let near = |r: &Vec<P3>| if free { far(&r[0]).min(far(&r[r.len() - 1])) } else { far(&r[0]) };
            let same = left[0].0;
            let i = (0..left.len()).take_while(|i| free || left[*i].0 == same).min_by(|&i, &j| near(&left[i].1).total_cmp(&near(&left[j].1))).unwrap();
            let mut r = left.remove(i).1;
            if free && far(&r[r.len() - 1]) < far(&r[0]) {
                r.reverse();
            }
            let b = r[0];
            let b2 = [b[0], b[1]];
            // With a ramp the tool first stops on top of the material.
            let to = if how.ramp > 0.0 { [b[0], b[1], above.max(b[2])] } else { b };
            let mut down = true;
            if !first && dist(a2, b2) <= tool.stepover * 3.0 && room.as_ref().is_none_or(|r| along(a2, b2, 0.25).all(|q| vector::contains(r, q))) {
                let link: Vec<P3> = along(a2, b2, tip.res).map(at).collect();
                simplify(&link, tol).iter().for_each(|q| p.cut(*q));
                down = false;
            } else if p.moves.is_empty() {
                p.enter(to);
            } else {
                // Cross what is already cleared if that is quicker than the safe height.
                // At normal feed: not every controller moves in a straight line at rapid speed.
                let height = |q: P2| {
                    let s = if how.start > 0.0 { tool.radius() } else { tool.stepover };
                    // Where nothing was cut, the material may reach up to the block top.
                    let one = |q: P2| { let v = surf(q); if v > -how.start - 0.01 { 0.0 } else { v.max(clear) } };
                    if area.is_some() {
                        return 0.0;
                    }
                    (0..8).map(|k| (k as f64 * std::f64::consts::FRAC_PI_4).sin_cos()).map(|(y, x)| one([q[0] + x * s, q[1] + y * s])).fold(one(q), f64::max)
                };
                let h = along(a2, b2, (tool.radius() / 4.0).max(tip.res)).map(height).fold(f64::MIN, f64::max) + CLEAR;
                let rapid = Machine::now().rapid;
                let low = ((h - a[2]).max(0.0) + dist(a2, b2)) / tool.feed + (h - clear - CLEAR) / rapid;
                let high = (2.0 * safe - a[2] - clear - CLEAR + dist(a2, b2)) / rapid;
                if h < safe && low < high {
                    let h = h.max(a[2]);
                    p.cut([a[0], a[1], h]);
                    p.cut([b[0], b[1], h]);
                    p.drop_to(to, clear);
                } else {
                    p.enter_from(to, clear);
                }
            }
            if down && how.ramp > 0.0 {
                ramp_in(&mut p, &r, to[2], how.ramp, tool.diameter * 4.0);
            }
            first = false;
            simplify(&r, tol).iter().for_each(|q| p.cut(*q));
        }
        // Crosswise, the lines of the next level were last followed two levels before it.
        clear = if sets.len() == 1 { level } else if n == 0 { 0.0 } else { above };
        above = level;
    }
    p.lift();
    p
}

/// Rotates a closed ring so it starts at the vertex nearest to `p`.
fn start_near(ring: &[P2], p: P2) -> Vec<P2> {
    let k = (0..ring.len()).min_by(|&a, &b| dist(ring[a], p).total_cmp(&dist(ring[b], p))).unwrap_or(0);
    ring[k..].iter().chain(&ring[..k]).copied().collect()
}

/// Something to cut at one height. Lower groups come first.
#[derive(Clone)]
struct Piece {
    pts: Vec<P2>,
    ring: bool,
    /// Lines only: may be cut from either end.
    either: bool,
    group: usize,
}

fn rings(all: Vec<Vec<P2>>) -> Vec<Piece> {
    all.into_iter().map(|pts| Piece { pts, ring: true, either: false, group: 0 }).collect()
}

/// Cuts pieces at one height, nearest first, staying down only when the link is inside `area`.
/// `above` is the height the whole area has been cleared to before, if it was. `on` says that the
/// tool is already down in this area. `top` is where the material starts, and `ramp` the angle for going in.
#[allow(clippy::too_many_arguments)]
fn pieces_at(p: &mut Path, mut left: Vec<Piece>, z: f64, above: Option<f64>, area: &[Region], max_link: f64, on: bool, top: f64, ramp: f64, reach: f64) {
    let mut first = !on;
    while !left.is_empty() {
        let l = p.last();
        let here = [l[0], l[1]];
        let near = |r: &Piece| match (r.ring, r.either) {
            (true, _) => r.pts.iter().map(|q| dist(*q, here)).fold(f64::MAX, f64::min),
            (_, true) => dist(r.pts[0], here).min(dist(r.pts[r.pts.len() - 1], here)),
            _ => dist(r.pts[0], here),
        };
        let group = left.iter().map(|r| r.group).min().unwrap();
        let k = (0..left.len()).filter(|k| left[*k].group == group).min_by(|&a, &b| near(&left[a]).total_cmp(&near(&left[b]))).unwrap();
        let piece = left.swap_remove(k);
        let mut r = piece.pts;
        if piece.ring {
            r = start_near(&r, here);
            r.push(r[0]);
        } else if piece.either && dist(r[r.len() - 1], here) < dist(r[0], here) {
            r.reverse();
        }
        let inside = || along(here, r[0], 0.1).all(|q| vector::contains(area, q));
        let flat: Vec<P3> = r.iter().map(|q| [q[0], q[1], z]).collect();
        if !first && dist(here, r[0]) <= max_link && inside() {
            p.cut(flat[0]);
        } else {
            // With a ramp the tool first stops on top of the material.
            let to = if ramp > 0.0 { above.unwrap_or(top).max(z) } else { z };
            let to = [r[0][0], r[0][1], to];
            if let Some(h) = above.filter(|_| inside()) {
                // Everything in between is cleared down to here already.
                if dist(here, r[0]) > 1e-9 {
                    p.cut([l[0], l[1], h + 0.2]);
                    p.cut([r[0][0], r[0][1], h + 0.2]);
                }
                p.go(to, Kind::Plunge);
            } else {
                p.enter_from(to, above.unwrap_or(0.0));
            }
            if ramp > 0.0 {
                ramp_in(p, &flat, to[2], ramp, reach);
            }
        }
        first = false;
        flat[1..].iter().for_each(|q| p.cut(*q));
    }
}

/// Whether every point of `ring` lies within `d` of one of the others.
fn beside(ring: &[P2], others: &[Vec<P2>], d: f64) -> bool {
    ring.iter().all(|q| others.iter().any(|o| closest(o, *q).0 <= d))
}

/// Distance from a closed ring, and how far along the ring the closest point is.
fn closest(ring: &[P2], q: P2) -> (f64, f64) {
    let (mut best, mut s) = ((f64::MAX, 0.0), 0.0);
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
        let len = dist(a, b);
        let t = if len > 0.0 { (((q[0] - a[0]) * (b[0] - a[0]) + (q[1] - a[1]) * (b[1] - a[1])) / (len * len)).clamp(0.0, 1.0) } else { 0.0 };
        let d = dist(q, [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
        if d < best.0 {
            best = (d, s + len * t);
        }
        s += len;
    }
    best
}

/// A last pass is only safe where the cut before it made room for the tool.
const BESIDE: f64 = 3.0;

fn inset_rings(area: &[Region], step: f64) -> Vec<Vec<Vec<P2>>> {
    let (mut all, mut k) = (vec![], 0);
    loop {
        let r = vector::offset(area, -step * k as f64);
        if r.is_empty() {
            return all;
        }
        all.push(r.concat());
        k += 1;
    }
}

pub fn pocket(art: &[Region], tool: &Tool, start: f64, depth: f64, how: &How, safe: f64) -> Result<Path, String> {
    let mut p = Path::new(safe);
    // Wider steps would leave slivers in the middle and in corners.
    let step = tool.stepover.min(tool.radius() * 0.9);
    let reach = tool.diameter * 4.0;
    let mut any = false;
    for shape in art {
        let one = std::slice::from_ref(shape);
        let wall = vector::offset(one, -tool.radius() - how.leave);
        if wall.is_empty() {
            continue;
        }
        any = true;
        // Rings lie with the wall on their right, which is climb milling.
        let back = how.way == Way::Conventional;
        let mut walls = wall.concat();
        if back {
            walls.iter_mut().for_each(|r| r.reverse());
        }
        let mut area = vector::offset(one, -tool.radius() - how.leave - how.last);
        let last = how.last > 0.0 && walls.iter().all(|r| beside(r, &area.concat(), how.last * BESIDE + 0.05));
        if !last {
            area = wall;
        }
        let room = vector::offset(&area, 0.02);
        // With one direction only, rings go outwards, so the uncut side is always the same.
        let pattern = how.pattern.or((how.way != Way::Both).then_some(Pattern::RingsOut));
        let lines = matches!(pattern, Some(Pattern::Lines | Pattern::Cross));
        let work: Vec<Piece> = if lines {
            let (lo, hi) = vector::bounds(&area).unwrap();
            strokes(lo, [hi[0] - lo[0], hi[1] - lo[1]], Some(&area), step, how.angle, Pattern::Lines, how.way).into_iter().enumerate()
                .map(|(k, s)| Piece { pts: s.pts, ring: false, either: how.way == Way::Both, group: if how.way == Way::Both { 0 } else { k } }).collect()
        } else {
            let all = inset_rings(&area, step);
            let n = all.len();
            all.into_iter().enumerate().flat_map(|(k, r)| r.into_iter().map(move |r| (k, r))).map(|(k, mut r)| {
                let inward = pattern == Some(Pattern::RingsIn);
                // Going inwards, only the first ring has a wall; the others have uncut material on the inside.
                if how.way != Way::Both && back != (inward && k > 0) {
                    r.reverse();
                }
                Piece { pts: r, ring: true, either: false, group: match pattern { Some(Pattern::RingsOut) => n - k, Some(_) => k, None => 0 } }
            }).collect()
        };
        let mut edge = area.concat();
        if back {
            edge.iter_mut().for_each(|r| r.reverse());
        }
        let mut above = None;
        for z in levels(-start, -start - depth, tool.stepdown) {
            pieces_at(&mut p, work.clone(), z, above, &room, step * 2.0, false, -start, how.ramp, reach);
            if lines {
                pieces_at(&mut p, rings(edge.clone()), z, above, &room, step * 2.0, !work.is_empty(), -start, how.ramp, reach);
            }
            above = Some(z);
        }
        if last {
            pieces_at(&mut p, rings(walls), -start - depth, None, &[], 0.0, false, -start, 0.0, reach);
        }
    }
    p.lift();
    if any { Ok(p) } else { Err(tr("The tool does not fit into this shape").into()) }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Side {
    Outside,
    Inside,
    On,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tabs {
    pub count: u32,
    pub width: f64,
    pub height: f64,
}

pub fn profile(art: &[Region], tool: &Tool, side: Side, start: f64, depth: f64, tabs: Tabs, how: &How, safe: f64) -> Result<Path, String> {
    let r = tool.radius();
    let around = |more: f64| match side {
        Side::Outside => vector::offset(art, r + more),
        Side::Inside => vector::offset(art, -r - more),
        Side::On => art.to_vec(),
    };
    let mut walls = around(how.leave).concat();
    let mut paths = around(how.leave + how.last);
    let last = how.last > 0.0 && side != Side::On && walls.iter().all(|w| beside(w, &paths.concat(), how.last * BESIDE + 0.05));
    if !last {
        paths = around(how.leave);
    }
    if paths.is_empty() {
        return Err(tr("The tool does not fit inside this shape").into());
    }
    let mut p = Path::new(safe);
    let mut rings = paths.concat();
    // Holes first, so the part is still held while they are cut.
    let area = |c: &Vec<P2>| (0..c.len()).map(|i| { let (a, b) = (c[i], c[(i + 1) % c.len()]); a[0] * b[1] - b[0] * a[1] }).sum::<f64>().abs();
    rings.sort_by(|a, b| area(a).total_cmp(&area(b)));
    // Climb milling unless asked otherwise.
    let turn = (side == Side::Outside) != (how.way == Way::Conventional);
    let mut done = vec![];
    for ring in &mut rings {
        if turn {
            ring.reverse();
        }
        let l = p.last();
        let mut c = start_near(ring, [l[0], l[1]]);
        c.push(c[0]);
        let total: f64 = c.windows(2).map(|w| dist(w[0], w[1])).sum();
        let bottom = -start - depth;
        let (tab_z, tab_w) = (bottom + tabs.height, tabs.width + tool.diameter);
        let tab_top = |s: f64| {
            let pitch = total / tabs.count.max(1) as f64;
            let off = (s.rem_euclid(total) + pitch / 2.0) % pitch;
            if tabs.count > 0 && (off - pitch).abs().min(off) < tab_w / 2.0 { tab_z } else { f64::MIN }
        };
        // One descent, then lap after lap without lifting: each level ramps down from
        // where the last one stopped, and passes over its own ramp again at full depth.
        let mut from = -start;
        p.enter([c[0][0], c[0][1], from]);
        let mut s0 = 0.0;
        for z in levels(-start, bottom, tool.stepdown) {
            let ramp = if how.ramp > 0.0 { ((from - z) / how.ramp.to_radians().tan()).max(0.1) } else { ((from - z) * 5.0).clamp(1.0, 50.0).min(total) };
            let end = s0 + total + ramp;
            let mut s = (s0 / total).floor() * total;
            'level: loop {
                for w in c.windows(2) {
                    let len = dist(w[0], w[1]);
                    let m = (len / 0.25).ceil().max(1.0) as usize;
                    for k in 1..=m {
                        let mut d = s + len * k as f64 / m as f64;
                        if d <= s0 {
                            continue;
                        }
                        let last = d >= end;
                        d = d.min(end);
                        let t = if len > 0.0 { (d - s) / len } else { 0.0 };
                        let zz = (from + (z - from) * ((d - s0) / ramp).min(1.0)).max(tab_top(d));
                        p.cut([w[0][0] + (w[1][0] - w[0][0]) * t, w[0][1] + (w[1][1] - w[0][1]) * t, zz]);
                        if last {
                            break 'level;
                        }
                    }
                    s += len;
                }
            }
            (from, s0) = (z, end);
        }
        p.lift();
        c.pop();
        done.push((c, total));
    }
    if last {
        walls.sort_by(|a, b| area(a).total_cmp(&area(b)));
        for w in &mut walls {
            if turn {
                w.reverse();
            }
            let l = p.last();
            let mut c = start_near(w, [l[0], l[1]]);
            // Once round and a little further, over the tabs where the cut before left them.
            c.push(c[0]);
            let round = trail(&c, 0.25);
            let more = round.iter().skip(1).take(8).copied().collect::<Vec<_>>();
            let bottom = -start - depth;
            let height = |q: P2| {
                let (ring, total) = done.iter().min_by(|a, b| closest(&a.0, q).0.total_cmp(&closest(&b.0, q).0)).unwrap();
                let pitch = total / tabs.count.max(1) as f64;
                let off = (closest(ring, q).1 + pitch / 2.0) % pitch;
                if tabs.count > 0 && (off - pitch).abs().min(off) < (tabs.width + tool.diameter) / 2.0 { bottom + tabs.height } else { bottom }
            };
            for (k, q) in round.into_iter().chain(more).enumerate() {
                let q = [q[0], q[1], height(q)];
                if k == 0 { p.enter(q) } else { p.cut(q) }
            }
            p.lift();
        }
    }
    p.moves = compress(&p.moves);
    Ok(p)
}

/// Merges straight runs of cutting moves.
fn compress(m: &[Move]) -> Vec<Move> {
    let mut out: Vec<Move> = vec![];
    let mut i = 0;
    while i < m.len() {
        if m[i].kind != Kind::Cut || out.is_empty() {
            out.push(m[i]);
            i += 1;
            continue;
        }
        let mut pts = vec![out.last().unwrap().p];
        while i < m.len() && m[i].kind == Kind::Cut {
            pts.push(m[i].p);
            i += 1;
        }
        out.extend(simplify(&pts, 0.002).into_iter().skip(1).map(|p| Move { p, kind: Kind::Cut }));
    }
    out
}

pub fn vcarve(art: &[Region], tool: &Tool, start: f64, max_depth: f64, safe: f64) -> Result<Path, String> {
    let Shape::V { angle } = tool.shape else { return Err(tr("V-carving needs a V-bit").into()) };
    let k = (angle.to_radians() / 2.0).tan();
    // Never deeper than the cone itself: above it the shank would rub.
    let limit = max_depth.min(tool.radius() / k);
    let rmax = limit * k;
    let mut walks = vcarve::medial_walks(art)?;
    let flat = vector::offset(art, -rmax);
    let bottom = walks.iter().flatten().map(|q| q[2] / k).fold(0.0, f64::max).min(limit);
    if bottom <= 0.0 {
        return Err(tr("Nothing to carve in this shape").into());
    }
    let mut p = Path::new(safe);
    // Wide areas get a flat floor, cut before the detail.
    if !flat.is_empty() {
        let (inner, room) = (inset_rings(&flat, tool.stepover).concat(), vector::offset(&flat, 0.02));
        let mut above = None;
        for z in levels(0.0, -limit, tool.stepdown) {
            pieces_at(&mut p, rings(inner.clone()), z - start, above, &room, tool.stepover * 2.0, false, -start, 0.0, 0.0);
            above = Some(z - start);
        }
    }
    while !walks.is_empty() {
        let l = p.last();
        // Lines can be cut from either end.
        let far = |q: &P3| dist([q[0], q[1]], [l[0], l[1]]);
        let key = |w: &Vec<P3>| far(&w[0]).min(far(&w[w.len() - 1]));
        let i = (0..walks.len()).min_by(|&a, &b| key(&walks[a]).total_cmp(&key(&walks[b]))).unwrap();
        let mut w = walks.swap_remove(i);
        if far(&w[w.len() - 1]) < far(&w[0]) {
            w.reverse();
        }
        let deep = w.iter().map(|q| q[2] / k).fold(0.0, f64::max).min(limit);
        let mut prev = 0.0;
        for z in levels(0.0, -deep, tool.stepdown) {
            let mut down = false;
            for s in w.windows(2) {
                let useless = |q: &P3| q[2] > rmax + 1e-6 || -q[2] / k > prev - 1e-9;
                if useless(&s[0]) && useless(&s[1]) {
                    down = false;
                    continue;
                }
                let at = |q: P3| [q[0], q[1], (-q[2] / k).max(z).max(-limit) - start];
                if !down {
                    p.enter(at(s[0]));
                    down = true;
                }
                p.cut(at(s[1]));
            }
            prev = z;
            w.reverse(); // the next pass starts where this one ends
        }
    }
    p.lift();
    p.moves = compress(&p.moves);
    Ok(p)
}
