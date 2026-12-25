use crate::{P3, lang::{say, tr}, ops::{Kind, Move, Path}, tool::Tool};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Plain-text output profile. Placeholders: {name} {tool} {number} {rpm} {safe} {feed} {plunge}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Post {
    pub name: String,
    pub extension: String,
    pub header: Vec<String>,
    pub footer: Vec<String>,
    pub rapid: String,
    pub cut: String,
    pub decimals: usize,
    pub feed_decimals: usize,
    /// 0 turns line numbers off.
    pub number_step: u32,
    pub crlf: bool,
    /// Repeat G0/G1 on every line, for controllers that need it.
    pub repeat_g: bool,
}

pub fn posts() -> Vec<Post> {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    vec![
        Post {
            name: "SMC5D-P32".into(),
            extension: "NC".into(),
            header: s(&["%", "1210", "G00 G40 G90 G71", "( {name} )", "( T{number}: {tool} )", "T{number} M06 S{rpm} M3", "G00 Z{safe}"]),
            footer: s(&["S0 M05 M09", "M30", "%"]),
            rapid: "G00".into(), cut: "G01".into(), decimals: 3, feed_decimals: 1, number_step: 10, crlf: true, repeat_g: true,
        },
        Post {
            name: "GRBL".into(),
            extension: "nc".into(),
            header: s(&["( {name} )", "( {tool} )", "G21 G90 G17 G94", "G0 Z{safe}", "M3 S{rpm}", "G4 P3"]),
            footer: s(&["M5", "M30"]),
            rapid: "G0".into(), cut: "G1".into(), decimals: 3, feed_decimals: 0, number_step: 0, crlf: false, repeat_g: false,
        },
        Post {
            name: "LinuxCNC / Mach".into(),
            extension: "ngc".into(),
            header: s(&["%", "( {name} )", "( {tool} )", "G21 G90 G17 G40 G49 G80 G94", "T{number} M6", "G0 Z{safe}", "M3 S{rpm}", "G4 P3"]),
            footer: s(&["M5", "M30", "%"]),
            rapid: "G0".into(), cut: "G1".into(), decimals: 3, feed_decimals: 0, number_step: 0, crlf: false, repeat_g: false,
        },
    ]
}

/// Comments must stay plain ASCII without brackets, or some controllers stop reading.
pub fn plain(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        match c {
            'ä' => o.push_str("ae"),
            'ö' => o.push_str("oe"),
            'ü' => o.push_str("ue"),
            'Ä' => o.push_str("Ae"),
            'Ö' => o.push_str("Oe"),
            'Ü' => o.push_str("Ue"),
            'ß' => o.push_str("ss"),
            '(' | ')' | '%' | ';' => o.push(' '),
            c if c.is_ascii() && !c.is_ascii_control() => o.push(c),
            _ => o.push('_'),
        }
    }
    o
}

pub fn write(path: &Path, tool: &Tool, name: &str, notes: &[&str], post: &Post) -> Result<String, String> {
    if path.moves.is_empty() {
        return Err(tr("This toolpath is empty").into());
    }
    if path.moves.iter().any(|m| m.p.iter().any(|v| !v.is_finite())) {
        return Err(tr("This toolpath has invalid coordinates").into());
    }
    let d = post.decimals;
    let num = |v: f64| {
        let s = format!("{v:.d$}");
        if s.trim_start_matches('-').chars().all(|c| c == '0' || c == '.') { s.trim_start_matches('-').to_string() } else { s }
    };
    let fill = |l: &String| {
        l.replace("{name}", &plain(name))
            .replace("{tool}", &plain(&tool.name))
            .replace("{number}", &tool.number.to_string())
            .replace("{rpm}", &format!("{:.0}", tool.rpm))
            .replace("{safe}", &num(path.safe))
            .replace("{feed}", &format!("{:.0}", tool.feed))
            .replace("{plunge}", &format!("{:.0}", tool.plunge))
    };
    let mut lines: Vec<String> = vec![];
    // Setup notes go right after the job name, or first if there is none.
    let at = post.header.iter().position(|l| l.contains("{name}")).map_or(0, |k| k + 1);
    for (k, l) in post.header.iter().enumerate() {
        if k == at {
            lines.extend(notes.iter().map(|n| format!("( {} )", plain(n))));
        }
        lines.push(fill(l));
    }
    let mut last: [String; 3] = [String::new(), String::new(), num(path.safe)];
    let (mut g, mut feed) = ("", 0.0);
    // Nobody knows where the machine stands, so it first goes sideways at the safe height,
    // even when the path itself starts right there.
    let f = path.moves[0].p;
    let start = Move { p: [f[0], f[1], path.safe], kind: Kind::Rapid };
    for m in std::iter::once(&start).chain(&path.moves) {
        let word = if m.kind == Kind::Rapid { &post.rapid } else { &post.cut };
        let mut l = String::new();
        for (a, axis) in ["X", "Y", "Z"].iter().enumerate() {
            let v = num(m.p[a]);
            if v != last[a] {
                l += &format!(" {axis}{v}");
                last[a] = v;
            }
        }
        if l.is_empty() {
            continue;
        }
        if post.repeat_g || g != word {
            l = format!("{word}{l}");
            g = word;
        }
        let f = match m.kind {
            Kind::Rapid => feed,
            Kind::Plunge => tool.plunge,
            Kind::Cut => tool.feed,
        };
        if f != feed {
            l += &format!(" F{f:.*}", post.feed_decimals);
            feed = f;
        }
        lines.push(l.trim_start().to_string());
    }
    lines.extend(post.footer.iter().map(fill));
    let end = if post.crlf { "\r\n" } else { "\n" };
    let mut n = 0;
    Ok(lines.iter().flat_map(|l| [numbered(l, &mut n, post), end.into()]).collect())
}

fn numbered(l: &str, n: &mut u32, post: &Post) -> String {
    if post.number_step > 0 && l.starts_with(|c: char| "GMTS(".contains(c)) {
        *n += post.number_step;
        format!("N{n} {l}")
    } else {
        l.into()
    }
}

/// A line without its line number.
pub fn bare(l: &str) -> &str {
    match l.strip_prefix(['N', 'n']) {
        Some(r) if r.starts_with(|c: char| c.is_ascii_digit()) => r.trim_start_matches(|c: char| c.is_ascii_digit()).trim_start(),
        _ => l,
    }
}

/// Lines of a calculated file replaced by hand.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Edits {
    /// `stamp` of the calculated file. The edits fit no other.
    pub base: u64,
    /// New text by line, from 0. Empty deletes the line; several lines insert.
    pub lines: BTreeMap<usize, String>,
}

/// Fingerprint of everything that matters to the machine. Comments may change.
pub fn stamp(text: &str) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for l in text.lines() {
        for b in l.bytes().take_while(|b| *b != b'(').chain([b'\n']) {
            h = (h ^ b as u64).wrapping_mul(0x100000001b3);
        }
    }
    h
}

pub struct Merged {
    pub from: usize,
    pub text: String,
    pub changed: bool,
    /// Deleted by hand; `text` is what was there.
    pub gone: bool,
}

/// The calculated file with the edits in place and the line numbers in order.
pub fn merge(base: &str, edits: Option<&Edits>, post: &Post) -> Vec<Merged> {
    let mut n = 0;
    let mut out = vec![];
    for (from, l) in base.lines().enumerate() {
        match edits.and_then(|e| e.lines.get(&from)) {
            None => out.push(Merged { from, text: numbered(bare(l), &mut n, post), changed: false, gone: false }),
            Some(t) if t.is_empty() => out.push(Merged { from, text: bare(l).into(), changed: true, gone: true }),
            Some(t) => out.extend(t.lines().map(|l| Merged { from, text: numbered(l, &mut n, post), changed: true, gone: false })),
        }
    }
    out
}

/// Stricter than `read`, which skips over parts of files made by other programs.
pub fn check_line(l: &str) -> Result<(), String> {
    let bad = || Err(say!("Cannot read '{}'", l));
    if !l.is_ascii() || l.chars().any(|c| c.is_ascii_control()) || l.matches('(').count() != l.matches(')').count() {
        return bad();
    }
    if l == "%" || l.starts_with(['(', ';']) || l.chars().all(|c| c.is_ascii_digit()) {
        return Ok(());
    }
    let (mut depth, mut code) = (0, String::new());
    for c in l.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ';' if depth <= 0 => break,
            c if depth == 0 => code.push(c.to_ascii_uppercase()),
            _ => {}
        }
    }
    let mut seen = vec![];
    for c in code.chars().filter(|c| c.is_ascii_alphabetic()) {
        // One value per axis, and only words whose meaning is known.
        if !"NGXYZIJKFSMTPHD".contains(c) || ("XYZIJF".contains(c) && seen.contains(&c)) {
            return bad();
        }
        seen.push(c);
    }
    if code.starts_with(|c: char| c.is_ascii_alphabetic()) { Ok(()) } else { bad() }
}

/// Moves read from a file, with the line (from 0) and feed of each.
#[derive(Clone)]
pub struct Trace {
    pub path: Path,
    pub lines: Vec<usize>,
    pub feeds: Vec<f64>,
    /// Line from which on each axis has a known position.
    pub known: [Option<usize>; 3],
}

/// Reads moves back from G-code. Unknown motion is an error, never a guess.
pub fn read(data: &[u8]) -> Result<Path, String> {
    Ok(trace(&String::from_utf8_lossy(data))?.path)
}

pub fn trace(text: &str) -> Result<Trace, String> {
    let (mut lines, mut feeds, mut known, mut feed) = (vec![], vec![], [None; 3], 0.0);
    let mut path = Path::new(f64::MIN);
    let (mut at, mut mode, mut abs, mut unit): (P3, i32, bool, f64) = ([0.0; 3], 0, true, 1.0);
    for (no, raw) in text.lines().enumerate() {
        let mut line = String::new();
        let mut depth = 0;
        for c in raw.chars() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                ';' if depth <= 0 => break,
                c if depth <= 0 && !c.is_whitespace() => line.push(c.to_ascii_uppercase()),
                _ => {}
            }
        }
        let bad = |w: &str| say!("Line {}: cannot read '{}'", no + 1, w);
        let mut words = vec![];
        let mut rest = line.as_str();
        while let Some(c) = rest.chars().next() {
            if !c.is_ascii_alphabetic() {
                // Program markers and bare program numbers.
                if words.is_empty() { break } else { return Err(bad(rest)) }
            }
            let end = rest[1..].find(|c: char| !(c.is_ascii_digit() || "+-.".contains(c))).map_or(rest.len(), |k| k + 1);
            words.push((c, rest[1..end].parse::<f64>().map_err(|_| bad(rest))?));
            rest = &rest[end..];
        }
        let (mut to, mut ij, mut moved, mut radius) = (at, [0.0; 2], false, false);
        for &(c, v) in words.iter().filter(|w| w.0 == 'G') {
            match (v * 10.0).round() as i32 {
                g @ (0 | 10 | 20 | 30) => mode = g / 10,
                200 | 700 => unit = 25.4,
                210 | 710 => unit = 1.0,
                900 => abs = true,
                910 => abs = false,
                40 | 170 | 400 | 490 | 540..=590 | 640 | 800 | 940 | 911 => {}
                _ => return Err(bad(&format!("{c}{v}"))),
            }
        }
        for (c, v) in words {
            if let Some(a) = "XYZ".find(c) {
                to[a] = if abs { v * unit } else { at[a] + v * unit };
                moved = true;
                known[a].get_or_insert(no);
            } else if let Some(a) = "IJ".find(c) {
                ij[a] = v * unit;
            } else if c == 'F' {
                feed = v * unit;
            } else if c == 'R' {
                radius = true;
            }
        }
        if !moved {
            continue;
        }
        if mode >= 2 {
            if radius {
                return Err(say!("Line {}: arcs with R are not supported yet", no + 1));
            }
            let c = [at[0] + ij[0], at[1] + ij[1]];
            let r = ij[0].hypot(ij[1]);
            let a0 = (at[1] - c[1]).atan2(at[0] - c[0]);
            let mut sweep = (to[1] - c[1]).atan2(to[0] - c[0]) - a0;
            let tau = std::f64::consts::TAU;
            if mode == 2 && sweep >= -1e-9 { sweep -= tau }
            if mode == 3 && sweep <= 1e-9 { sweep += tau }
            let n = (sweep.abs() * r / 0.1).ceil().clamp(1.0, 5000.0) as usize;
            for k in 1..n {
                let t = k as f64 / n as f64;
                let a = a0 + sweep * t;
                path.moves.push(Move { p: [c[0] + r * a.cos(), c[1] + r * a.sin(), at[2] + (to[2] - at[2]) * t], kind: Kind::Cut });
            }
        }
        let kind = if mode == 0 {
            Kind::Rapid
        } else if to[0] == at[0] && to[1] == at[1] && to[2] < at[2] {
            Kind::Plunge
        } else {
            Kind::Cut
        };
        path.moves.push(Move { p: to, kind });
        lines.resize(path.moves.len(), no);
        feeds.resize(path.moves.len(), feed);
        at = to;
    }
    if path.moves.is_empty() {
        return Err(tr("No moves found in this file").into());
    }
    path.safe = path.moves.iter().map(|m| m.p[2]).fold(f64::MIN, f64::max).max(0.0);
    Ok(Trace { path, lines, feeds, known })
}
