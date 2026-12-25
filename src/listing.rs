//! One G-code file line by line, with the lines changed by hand and what they do to the cut.
use crate::{P3, gcode::{self, Trace}, lang::{say, tr}, ops::{Kind, Path}, project::{Op, Project}, sim};
use std::collections::HashSet;

pub struct Line {
    /// Line of the calculated file this one belongs to.
    pub from: usize,
    /// Number in the finished file, from 1. Deleted lines have none.
    pub no: Option<usize>,
    pub text: String,
    /// Changed by hand.
    pub changed: bool,
    /// Position after this line in the coordinates of the file; NaN where it is not known yet.
    pub at: P3,
    pub feed: f64,
    pub kind: Option<Kind>,
    /// Moves finished after this line.
    pub moves: usize,
}

pub struct Listing {
    pub lines: Vec<Line>,
    /// What the file really does, in block coordinates.
    pub path: Path,
    /// There are edits, but for a toolpath that has changed since. They are not in `lines`.
    pub stale: bool,
    pub edited: usize,
    pub warnings: Vec<String>,
}

impl Listing {
    pub fn new(p: &Project, op: &Op, calculated: &Path, name: &str) -> Result<Listing, String> {
        let base = p.gcode(op, calculated, name)?;
        let edits = op.edits.as_ref().filter(|e| e.base == gcode::stamp(&base));
        let merged = gcode::merge(&base, edits, &p.post);
        let text = |all: &[gcode::Merged]| all.iter().filter(|m| !m.gone).map(|m| m.text.as_str()).collect::<Vec<_>>().join("\n");
        let trace = gcode::trace(&text(&merged))?;
        let zero = p.zero_at(op.face);
        let mut warnings = vec![];
        if edits.is_some() {
            warnings = check(p, op, &inside(gcode::trace(&base)?, zero), &inside(trace.clone(), zero));
        }
        let (mut lines, mut no, mut moves) = (Vec::with_capacity(merged.len()), 0, 0);
        let (mut at, mut feed) = ([f64::NAN; 3], 0.0);
        for m in merged {
            let mut kind = None;
            if !m.gone {
                while trace.lines.get(moves) == Some(&no) {
                    kind = Some(trace.path.moves[moves].kind);
                    feed = trace.feeds[moves];
                    moves += 1;
                }
                if kind.is_some() {
                    let q = trace.path.moves[moves - 1].p;
                    at = std::array::from_fn(|a| if trace.known[a].is_some_and(|k| k <= no) { q[a] } else { f64::NAN });
                }
                no += 1;
            }
            let here = if kind.is_some() { at } else { [f64::NAN; 3] };
            lines.push(Line { from: m.from, no: (!m.gone).then_some(no), text: m.text, changed: m.changed, at: here, feed, kind, moves });
        }
        Ok(Listing { lines, path: inside(trace, zero).path, stale: op.edits.is_some() && edits.is_none(), edited: edits.map_or(0, |e| e.lines.len()), warnings })
    }

    /// The finished file.
    pub fn text(&self, crlf: bool) -> String {
        let end = if crlf { "\r\n" } else { "\n" };
        self.lines.iter().filter(|l| l.no.is_some()).flat_map(|l| [l.text.as_str(), end]).collect()
    }
}

/// From the coordinates of the file to those of the block.
fn inside(mut t: Trace, zero: P3) -> Trace {
    t.path.moves.iter_mut().for_each(|m| m.p = std::array::from_fn(|a| m.p[a] + zero[a]));
    t.path.safe += zero[2];
    t
}

/// What the edited file does that the calculated one did not.
fn check(p: &Project, op: &Op, old: &Trace, new: &Trace) -> Vec<String> {
    let mut out = vec![];
    let key = |a: P3, b: P3| [a, b].map(|q| q.map(|v| (v * 1000.0).round() as i64));
    let rapids = |t: &Trace| {
        let mut at = [0.0, 0.0, t.path.safe];
        t.path.moves.iter().zip(&t.lines).filter_map(|(m, l)| {
            let from = std::mem::replace(&mut at, m.p);
            (m.kind == Kind::Rapid).then_some((from, m.p, *l))
        }).collect::<Vec<_>>()
    };
    let known: HashSet<_> = rapids(old).iter().map(|r| key(r.0, r.1)).collect();
    // Straight up is always fine.
    let risky: Vec<_> = rapids(new).into_iter().filter(|(a, b, _)| {
        let up = a[0] == b[0] && a[1] == b[1] && b[2] >= a[2];
        !up && a[2].min(b[2]) < -1e-6 && !known.contains(&key(*a, *b))
    }).collect();
    if let Some(r) = risky.first() {
        out.push(say!("Line {}: new fast move below the top of the block. It may hit material.", r.2 + 1));
    }
    let top = |t: &Trace, k: Kind| t.path.moves.iter().zip(&t.feeds).filter(|(m, _)| m.kind == k).map(|(_, f)| *f).fold(0.0, f64::max);
    for (k, what) in [(Kind::Cut, tr("Cutting")), (Kind::Plunge, tr("Plunging"))] {
        let (a, b) = (top(old, k), top(new, k));
        if b > a + 0.5 {
            out.push(say!("{} at up to {} mm/min instead of {}", what, b.round(), a.round()));
        }
    }
    if new.path.moves.iter().zip(&new.feeds).any(|(m, f)| m.kind != Kind::Rapid && *f <= 0.0) {
        out.push(tr("Some cutting moves have no feed").into());
    }
    let res = 0.1f64.max((p.stock.width * p.stock.height / 2.5e6).sqrt());
    let carve = |t: &Trace| {
        let mut g = p.blank(res, 0.0);
        sim::carve(&mut g, &t.path, &op.tool);
        g
    };
    let (a, b) = (carve(old), carve(new));
    let deeper = a.z.iter().zip(&b.z).map(|(a, b)| a - b).fold(0.0, f32::max);
    if deeper > 0.05 {
        out.push(say!("Cuts up to {} mm deeper than calculated", format!("{deeper:.2}")));
    }
    let range = |t: &Trace, a: usize| t.path.moves.iter().map(|m| m.p[a]).fold((f64::MAX, f64::MIN), |r, v| (r.0.min(v), r.1.max(v)));
    if (0..2).any(|k| { let (o, n) = (range(old, k), range(new, k)); n.0 < o.0 - 0.01 || n.1 > o.1 + 0.01 }) || range(new, 2).0 < range(old, 2).0 - 0.01 {
        out.push(tr("Leaves the area of the calculated toolpath").into());
    }
    out
}
