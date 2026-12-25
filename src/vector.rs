use crate::{P2, lang::{say, tr}};
use i_overlay::{
    core::{fill_rule::FillRule, overlay_rule::OverlayRule},
    float::simplify::SimplifyShape,
    float::single::SingleFloatOverlay,
    mesh::{float::outline::offset::OutlineOffset, float::style::{LineJoin, OutlineStyle}},
};

/// An outer contour followed by its holes. Contours are closed; the last point is not repeated.
pub type Region = Vec<Vec<P2>>;

/// Turns raw outlines into clean regions with holes.
pub fn clean(contours: &[Vec<P2>], even_odd: bool) -> Vec<Region> {
    let c: Vec<Vec<P2>> = contours.iter().filter(|c| c.len() > 2).cloned().collect();
    if c.is_empty() {
        return vec![];
    }
    c.simplify_shape(if even_odd { FillRule::EvenOdd } else { FillRule::NonZero })
}

/// Grows (d > 0) or shrinks (d < 0) regions, with round corners.
pub fn offset(regions: &[Region], d: f64) -> Vec<Region> {
    if regions.is_empty() || d.abs() < 1e-9 {
        return regions.to_vec();
    }
    // Arc chords stay within about 0.005 mm of the true arc.
    let ang = (2.0 * (1.0 - (0.005 / d.abs()).min(0.5)).acos()).clamp(0.02, 0.6);
    regions.to_vec().outline(&OutlineStyle::new(d).line_join(LineJoin::Round(ang)))
}

pub fn difference(a: &[Region], b: &[Region]) -> Vec<Region> {
    if a.is_empty() || b.is_empty() {
        return a.to_vec();
    }
    a.to_vec().overlay(&b.to_vec(), OverlayRule::Difference, FillRule::NonZero)
}

pub fn intersection(a: &[Region], b: &[Region]) -> Vec<Region> {
    if a.is_empty() || b.is_empty() {
        return vec![];
    }
    a.to_vec().overlay(&b.to_vec(), OverlayRule::Intersect, FillRule::NonZero)
}

/// The parts of the line from a to b that lie inside.
pub fn clip(regions: &[Region], a: P2, b: P2) -> Vec<[P2; 2]> {
    let d = [b[0] - a[0], b[1] - a[1]];
    let mut ts = vec![0.0, 1.0];
    for c in regions.iter().flatten() {
        for i in 0..c.len() {
            let (p, q) = (c[i], c[(i + 1) % c.len()]);
            let e = [q[0] - p[0], q[1] - p[1]];
            let det = d[0] * e[1] - d[1] * e[0];
            if det.abs() < 1e-12 {
                continue;
            }
            let w = [p[0] - a[0], p[1] - a[1]];
            let (t, u) = ((w[0] * e[1] - w[1] * e[0]) / det, (w[0] * d[1] - w[1] * d[0]) / det);
            if t > 0.0 && t < 1.0 && (-1e-9..=1.0 + 1e-9).contains(&u) {
                ts.push(t);
            }
        }
    }
    ts.sort_by(f64::total_cmp);
    let at = |t: f64| [a[0] + d[0] * t, a[1] + d[1] * t];
    let mut out: Vec<[f64; 2]> = vec![];
    for w in ts.windows(2) {
        if w[1] - w[0] > 1e-9 && contains(regions, at((w[0] + w[1]) / 2.0)) {
            match out.last_mut() {
                Some(l) if w[0] - l[1] < 1e-9 => l[1] = w[1],
                _ => out.push([w[0], w[1]]),
            }
        }
    }
    out.into_iter().map(|[s, e]| [at(s), at(e)]).filter(|[s, e]| (s[0] - e[0]).hypot(s[1] - e[1]) > 0.01).collect()
}

pub fn bounds(regions: &[Region]) -> Option<(P2, P2)> {
    let mut it = regions.iter().flatten().flatten();
    let f = *it.next()?;
    Some(it.fold((f, f), |(a, b), p| ([a[0].min(p[0]), a[1].min(p[1])], [b[0].max(p[0]), b[1].max(p[1])])))
}

/// Even-odd inside test over all contours.
pub fn contains(regions: &[Region], p: P2) -> bool {
    let mut inside = false;
    for c in regions.iter().flatten() {
        for i in 0..c.len() {
            let (a, b) = (c[i], c[(i + 1) % c.len()]);
            if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
                inside = !inside;
            }
        }
    }
    inside
}

fn curve(out: &mut Vec<P2>, pts: &[P2], tol: f64) {
    let a = *out.last().unwrap();
    let len: f64 = pts.iter().fold((0.0, a), |(l, p), q| (l + (q[0] - p[0]).hypot(q[1] - p[1]), *q)).0;
    let n = ((len / tol).sqrt() * 0.7).ceil().clamp(2.0, 200.0) as usize;
    for k in 1..=n {
        let t = k as f64 / n as f64;
        let mut w = vec![a];
        w.extend(pts);
        while w.len() > 1 {
            w = w.windows(2).map(|s| [s[0][0] + (s[1][0] - s[0][0]) * t, s[0][1] + (s[1][1] - s[0][1]) * t]).collect();
        }
        out.push(w[0]);
    }
}

struct Pen {
    done: Vec<Vec<P2>>,
    cur: Vec<P2>,
    scale: f64,
    dx: f64,
    dy: f64,
}
impl Pen {
    fn p(&self, x: f32, y: f32) -> P2 {
        [x as f64 * self.scale + self.dx, y as f64 * self.scale + self.dy]
    }
    fn end(&mut self) {
        let c = std::mem::take(&mut self.cur);
        if c.len() > 2 {
            self.done.push(c);
        }
    }
}
impl ttf_parser::OutlineBuilder for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.end();
        self.cur.push(self.p(x, y));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.cur.push(self.p(x, y));
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        let q = [self.p(a, b), self.p(x, y)];
        curve(&mut self.cur, &q, 0.02);
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        let q = [self.p(a, b), self.p(c, d), self.p(x, y)];
        curve(&mut self.cur, &q, 0.02);
    }
    fn close(&mut self) {
        self.end();
    }
}

/// Text outlines, lines centred on x = 0. `cap` is the height of capital letters in mm.
pub fn text(font: &[u8], index: u32, s: &str, cap: f64) -> Result<Vec<Region>, String> {
    let face = ttf_parser::Face::parse(font, index).map_err(|e| say!("Font problem: {}", e))?;
    let units = face.capital_height().filter(|h| *h > 0).map_or(face.units_per_em() as f64 * 0.7, |h| h as f64);
    let scale = cap / units;
    let mut pen = Pen { done: vec![], cur: vec![], scale, dx: 0.0, dy: 0.0 };
    for (n, line) in s.lines().enumerate() {
        let adv = |c: char| face.glyph_index(c).and_then(|g| face.glyph_hor_advance(g)).unwrap_or(0) as f64 * scale;
        pen.dx = -line.chars().map(adv).sum::<f64>() / 2.0;
        pen.dy = -(n as f64) * cap * 1.6;
        for c in line.chars() {
            let g = face.glyph_index(c).ok_or_else(|| say!("This font has no character '{}'", c))?;
            face.outline_glyph(g, &mut pen);
            pen.end();
            pen.dx += adv(c);
        }
    }
    Ok(clean(&pen.done, false))
}

/// Filled SVG shapes in mm (96 px per inch), Y pointing up.
pub fn svg(data: &[u8]) -> Result<Vec<Region>, String> {
    let tree = usvg::Tree::from_data(data, &usvg::Options::default(), &usvg::Resolvers::default()).map_err(|e| say!("SVG problem: {}", e))?;
    let mut all: Vec<Region> = vec![];
    fn walk(g: &usvg::Group, h: f64, all: &mut Vec<Region>) {
        for n in g.children() {
            match n {
                usvg::Node::Group(g) => walk(g, h, all),
                usvg::Node::Path(p) if p.is_visible() => {
                    use usvg::tiny_skia_path::PathSegment as S;
                    let k = 25.4 / 96.0;
                    let t = p.abs_transform();
                    let m = |q: usvg::tiny_skia_path::Point| {
                        let (x, y) = (q.x as f64, q.y as f64);
                        [
                            (t.sx as f64 * x + t.kx as f64 * y + t.tx as f64) * k,
                            (h - (t.ky as f64 * x + t.sy as f64 * y + t.ty as f64)) * k,
                        ]
                    };
                    let (mut done, mut cur): (Vec<Vec<P2>>, Vec<P2>) = (vec![], vec![]);
                    for s in p.data().segments() {
                        match s {
                            S::MoveTo(a) => {
                                done.push(std::mem::take(&mut cur));
                                cur.push(m(a));
                            }
                            S::LineTo(a) => cur.push(m(a)),
                            S::QuadTo(a, b) => curve(&mut cur, &[m(a), m(b)], 0.02),
                            S::CubicTo(a, b, c) => curve(&mut cur, &[m(a), m(b), m(c)], 0.02),
                            S::Close => {}
                        }
                    }
                    done.push(cur);
                    let eo = p.fill().is_some_and(|f| f.rule() == usvg::FillRule::EvenOdd);
                    all.extend(clean(&done, eo));
                }
                _ => {}
            }
        }
    }
    walk(tree.root(), tree.size().height() as f64, &mut all);
    if all.is_empty() {
        return Err(tr("No shapes found in the SVG. Convert text to paths first.").into());
    }
    Ok(clean(&all.concat(), false))
}

pub fn rect(x: f64, y: f64, w: f64, h: f64) -> Region {
    vec![vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]]]
}

pub fn circle(cx: f64, cy: f64, r: f64) -> Region {
    let n = 180;
    vec![(0..n).map(|k| (k as f64 / n as f64 * std::f64::consts::TAU).sin_cos()).map(|(s, c)| [cx + r * c, cy + r * s]).collect()]
}
