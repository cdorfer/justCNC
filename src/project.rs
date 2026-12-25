use crate::{P2, P3, gcode::{self, Post}, grid::Grid, lang::{say, tr}, mesh::Mesh, ops::{self, Area, How, Path, Side, Tabs}, sim, tool::{Shape, Tool}, vector::{self, Region}};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Face {
    Front,
    Back,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stock {
    pub width: f64,
    pub height: f64,
    pub thickness: f64,
    pub safe: f64,
    #[serde(default)]
    pub material: Material,
}

impl Default for Stock {
    fn default() -> Self {
        Stock { width: 120.0, height: 120.0, thickness: 40.0, safe: 5.0, material: Material::default() }
    }
}

/// Changes the look and the note in the G-code. Tools can hold their own cutting values for it.
/// Projects keep their own copy, so they look the same on another computer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "MaterialFile")]
pub struct Material {
    pub name: String,
    /// Freshly cut surface.
    pub color: [u8; 3],
    /// Strength of the wood grain in percent.
    pub grain: f64,
}

/// Older project files only hold the name of a built-in material.
#[derive(Deserialize)]
#[serde(untagged)]
enum MaterialFile {
    Name(String),
    Full { name: String, color: [u8; 3], grain: f64 },
}

impl From<MaterialFile> for Material {
    fn from(f: MaterialFile) -> Material {
        match f {
            MaterialFile::Full { name, color, grain } => Material { name, color, grain },
            MaterialFile::Name(n) => {
                let old = ["Softwood", "Hardwood", "Walnut", "Mdf", "Foam", "Plastic", "Aluminium"];
                default_materials().remove(old.iter().position(|o| *o == n).unwrap_or(0))
            }
        }
    }
}

impl Default for Material {
    fn default() -> Self {
        default_materials().remove(0)
    }
}

pub fn default_materials() -> Vec<Material> {
    let m = |name: &str, color, grain| Material { name: name.into(), color, grain };
    vec![
        m(tr("Softwood"), [237, 196, 140], 25.0),
        m(tr("Hardwood"), [204, 148, 97], 30.0),
        m(tr("Walnut"), [125, 89, 64], 60.0),
        m(tr("MDF"), [181, 150, 117], 0.0),
        m(tr("Foam"), [148, 194, 212], 0.0),
        m(tr("Plastic"), [222, 224, 224], 0.0),
        m(tr("Aluminium"), [189, 196, 204], 0.0),
    ]
}

impl Material {
    /// (untouched colour, freshly cut colour, strength of the wood grain)
    pub fn look(&self) -> ([f32; 3], [f32; 3], f32) {
        let cut = self.color.map(|c| c as f32 / 255.0);
        // Uncut wood is darker and warmer than fresh cuts.
        let raw = if self.grain > 0.0 { [0.86, 0.78, 0.69] } else { [0.83; 3] };
        (std::array::from_fn(|k| cut[k] * raw[k]), cut, self.grain as f32 / 100.0 * 0.05)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ZeroZ {
    #[default]
    Top,
    Bed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Flip {
    /// Left and right edges swap places.
    #[default]
    LeftRight,
    /// Front and rear edges swap places.
    FrontBack,
}

/// Where the machine's X0 Y0 Z0 sits. Toolpaths are kept relative to the lower
/// left corner on top of the block and only shifted when G-code is written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Zero {
    /// 0 = left or front, 1 = middle, 2 = right or rear.
    pub anchor: [u8; 2],
    pub shift: P2,
    pub z: ZeroZ,
}

impl Zero {
    pub fn label(&self) -> String {
        let xy = match self.anchor {
            [0, 0] => tr("front left"),
            [1, 0] => tr("front middle"),
            [2, 0] => tr("front right"),
            [0, 1] => tr("left middle"),
            [1, 1] => tr("centre"),
            [2, 1] => tr("right middle"),
            [0, 2] => tr("rear left"),
            [1, 2] => tr("rear middle"),
            _ => tr("rear right"),
        };
        let shift = if self.shift == [0.0; 2] { String::new() } else { format!(" X{:+.3} Y{:+.3}", self.shift[0], self.shift[1]) };
        say!("{}, Z0 on {}", xy.to_string() + &shift, if self.z == ZeroZ::Top { tr("block top") } else { tr("machine bed") })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Model {
    pub path: String,
    pub turns: Vec<usize>,
    pub width: f64,
    /// Total height in mm; 0 keeps the proportions.
    pub height_z: f64,
    /// How far the highest point sits below the top of the blank.
    pub top_gap: f64,
    pub center: P2,
}

impl Model {
    /// Places the mesh in the blank.
    pub fn place(&self, m: &Mesh) -> Mesh {
        let m = self.turns.iter().fold(m.clone(), |m, &a| m.quarter_turn(a));
        let (lo, hi) = m.bounds();
        let s = self.width / (hi[0] - lo[0]).max(1e-9);
        let sz = if self.height_z > 0.0 { self.height_z / (hi[2] - lo[2]).max(1e-9) } else { s };
        let (c, top) = (self.center, -self.top_gap);
        m.map(|p| {
            [
                (p[0] - (lo[0] + hi[0]) / 2.0) * s + c[0],
                (p[1] - (lo[1] + hi[1]) / 2.0) * s + c[1],
                (p[2] - hi[2]) * sz + top,
            ]
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Source {
    Text { text: String, font: String, cap: f64 },
    Svg { data: String, width: f64 },
    Rect { w: f64, h: f64 },
    Circle { d: f64 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Art {
    pub name: String,
    pub face: Face,
    pub source: Source,
    pub center: P2,
    pub angle: f64,
}

pub fn font_db() -> &'static fontdb::Database {
    static DB: std::sync::OnceLock<fontdb::Database> = std::sync::OnceLock::new();
    DB.get_or_init(|| {
        let mut d = fontdb::Database::new();
        d.load_system_fonts();
        d
    })
}

/// Names of upright regular fonts on this computer.
pub fn font_names() -> Vec<String> {
    let mut v: Vec<String> = font_db().faces().filter_map(|f| f.families.first().map(|n| n.0.clone())).filter(|n| !n.starts_with('.')).collect();
    v.sort();
    v.dedup();
    v
}

impl Art {
    pub fn regions(&self) -> Result<Vec<Region>, String> {
        let raw = match &self.source {
            Source::Text { text, font, cap } => {
                let q = fontdb::Query { families: &[fontdb::Family::Name(font), fontdb::Family::SansSerif], ..Default::default() };
                let db = font_db();
                let id = db.query(&q).or_else(|| db.faces().next().map(|f| f.id)).ok_or(tr("No fonts found"))?;
                db.with_face_data(id, |d, i| vector::text(d, i, text, *cap)).ok_or(tr("Could not open the font"))??
            }
            Source::Svg { data, .. } => vector::svg(data.as_bytes())?,
            Source::Rect { w, h } => vec![vector::rect(0.0, 0.0, *w, *h)],
            Source::Circle { d } => vec![vector::circle(0.0, 0.0, d / 2.0)],
        };
        let (lo, hi) = vector::bounds(&raw).ok_or(tr("This artwork is empty"))?;
        let s = if let Source::Svg { width, .. } = self.source { width / (hi[0] - lo[0]).max(1e-9) } else { 1.0 };
        let (sin, cos) = self.angle.to_radians().sin_cos();
        let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
        let f = |p: &P2| {
            let (x, y) = ((p[0] - c[0]) * s, (p[1] - c[1]) * s);
            [x * cos - y * sin + self.center[0], x * sin + y * cos + self.center[1]]
        };
        Ok(raw.iter().map(|r| r.iter().map(|c| c.iter().map(f).collect()).collect()).collect())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum OpKind {
    Facing { depth: f64 },
    Rough { angle: f64, allowance: f64 },
    /// `overrun`: how far the tool centre may pass the edge of the blank.
    Finish { angle: f64, overrun: f64 },
    Pocket { art: usize, start: f64, depth: f64 },
    Profile { art: usize, start: f64, depth: f64, side: Side, tabs: Tabs },
    VCarve { art: usize, start: f64, max_depth: f64 },
}

impl OpKind {
    pub fn label(&self) -> &'static str {
        match self {
            OpKind::Facing { .. } => tr("Facing"),
            OpKind::Rough { .. } => tr("3D roughing"),
            OpKind::Finish { .. } => tr("3D finishing"),
            OpKind::Pocket { .. } => tr("Pocket"),
            OpKind::Profile { .. } => tr("Cut-out"),
            OpKind::VCarve { .. } => tr("V-carve"),
        }
    }
    pub fn needs_model(&self) -> bool {
        matches!(self, OpKind::Rough { .. } | OpKind::Finish { .. })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Op {
    pub name: String,
    pub face: Face,
    pub tool: Tool,
    pub kind: OpKind,
    #[serde(default, skip_serializing_if = "How::usual")]
    pub how: How,
    /// File name chosen for the export; empty for the automatic one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub file: String,
    /// G-code lines changed by hand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edits: Option<gcode::Edits>,
}

impl Op {
    pub fn new(name: impl Into<String>, face: Face, tool: Tool, kind: OpKind) -> Op {
        Op { name: name.into(), face, tool, kind, how: How::default(), file: String::new(), edits: None }
    }
    /// Depth down to which everything should already be gone.
    pub fn start(&self) -> f64 {
        match self.kind {
            OpKind::Pocket { start, .. } | OpKind::Profile { start, .. } | OpKind::VCarve { start, .. } => start,
            OpKind::Facing { .. } | OpKind::Rough { .. } => self.how.start,
            OpKind::Finish { .. } => 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub stock: Stock,
    /// Zero points for the front and back setup.
    #[serde(default)]
    pub zero: [Zero; 2],
    #[serde(default)]
    pub models: Vec<Model>,
    /// How the block is turned over between the two sides.
    #[serde(default)]
    pub flip: Flip,
    /// Single model of older project files; moved into `models` on opening.
    #[serde(default, skip_serializing)]
    #[doc(hidden)]
    pub model: Option<Model>,
    pub art: Vec<Art>,
    pub ops: Vec<Op>,
    pub post: Post,
}

impl Default for Project {
    fn default() -> Self {
        Project {
            stock: Stock::default(),
            zero: Default::default(),
            models: vec![],
            flip: Flip::default(),
            model: None,
            art: vec![],
            ops: vec![],
            post: gcode::posts().remove(0),
        }
    }
}

/// Everything known about one calculated operation.
#[derive(Clone)]
pub struct Job {
    pub path: Path,
    pub minutes: f64,
    pub length: f64,
    pub deepest: f64,
}

impl Project {
    pub fn save(&self) -> String {
        serde_json::to_string_pretty(self).expect("project data is always valid JSON")
    }
    pub fn open(s: &str) -> Result<Project, String> {
        let mut p: Project = serde_json::from_str(s).map_err(|e| say!("This is not a justCNC project: {}", e))?;
        p.models.extend(p.model.take());
        Ok(p)
    }

    /// The same physical point, seen in the setup of the other side.
    pub fn turned(&self, p: P3) -> P3 {
        let z = -self.stock.thickness - p[2];
        match self.flip {
            Flip::LeftRight => [self.stock.width - p[0], p[1], z],
            Flip::FrontBack => [p[0], self.stock.height - p[1], z],
        }
    }

    pub fn faced(&self, face: Face) -> f64 {
        self.ops.iter().filter(|o| o.face == face).map(|o| if let OpKind::Facing { depth } = o.kind { o.how.checked().start + depth } else { 0.0 }).fold(0.0, f64::max)
    }

    /// Block thickness when this side's setup starts. The back is cut first,
    /// so facing it leaves a thinner block for the front.
    pub fn thickness_at(&self, face: Face) -> f64 {
        self.stock.thickness - if face == Face::Front { self.faced(Face::Back) } else { 0.0 }
    }

    /// Machine zero, measured from the lower left corner on top of the block.
    pub fn zero_at(&self, face: Face) -> P3 {
        let z = self.zero[face as usize];
        [
            self.stock.width * z.anchor[0].min(2) as f64 / 2.0 + z.shift[0],
            self.stock.height * z.anchor[1].min(2) as f64 / 2.0 + z.shift[1],
            if z.z == ZeroZ::Top { 0.0 } else { -self.thickness_at(face) },
        ]
    }

    /// Whether the calculation gives the same results. File names and edited G-code come after it.
    pub fn same_work(&self, o: &Project) -> bool {
        let Project { stock, zero, models, flip, model: _, art, ops, post } = self;
        let same = |a: &Op, b: &Op| {
            let Op { name, face, tool, kind, how, file: _, edits: _ } = a;
            (name, face, tool, kind, how) == (&b.name, &b.face, &b.tool, &b.kind, &b.how)
        };
        (stock, zero, models, flip, art, post) == (&o.stock, &o.zero, &o.models, &o.flip, &o.art, &o.post) && ops.len() == o.ops.len() && ops.iter().zip(&o.ops).all(|(a, b)| same(a, b))
    }

    /// Calculated G-code for one operation, in machine coordinates.
    pub fn gcode(&self, op: &Op, path: &Path, name: &str) -> Result<String, String> {
        let o = self.zero_at(op.face);
        if o.iter().any(|v| !v.is_finite()) {
            return Err(tr("The zero point is not valid").into());
        }
        let mut p = path.clone();
        p.safe -= o[2];
        p.moves.iter_mut().for_each(|m| m.p = std::array::from_fn(|i| m.p[i] - o[i]));
        let s = &self.stock;
        let block = say!("Block {} x {} x {} mm {}", s.width, s.height, (self.thickness_at(op.face) * 1000.0).round() / 1000.0, s.material.name);
        let zero = say!("Zero {}", self.zero[op.face as usize].label());
        gcode::write(&p, &op.tool, name, &[&block, &zero], &self.post)
    }

    pub fn blank(&self, res: f64, z: f32) -> Grid {
        Grid::new(0.0, 0.0, self.stock.width, self.stock.height, res, z)
    }

    /// Model surface over the blank. Around the model the floor is its lowest point.
    pub fn surface(&self, placed: &Mesh, res: f64) -> Grid {
        let floor = placed.bounds().0[2].max(-self.thickness_at(Face::Front));
        let mut g = self.blank(res, floor as f32);
        g.draw_mesh(placed);
        g
    }

    /// Like `surface`, but smooth and never above the block. Only for looking at.
    pub fn preview(&self, placed: &Mesh, res: f64) -> Grid {
        let mut g = self.surface(placed, res);
        let mut fine = self.blank(res, crate::grid::EMPTY);
        fine.draw(placed, false);
        // Nodes just off the edge of the model are only known from `surface`.
        g.z.iter_mut().zip(&fine.z).for_each(|(z, f)| *z = if *f > *z || f.is_infinite() { *z } else { f.max(-self.stock.thickness as f32) }.min(0.0));
        g
    }

    /// Grid spacing that resolves the tool tip without exhausting memory.
    pub fn resolution(&self, tool: &Tool) -> f64 {
        let r = match tool.shape {
            Shape::TaperedBall { tip_radius, .. } => tip_radius,
            Shape::V { .. } => 1.0,
            _ => tool.radius(),
        };
        let area = self.stock.width * self.stock.height;
        // The nodes must land on both edges of the blank as closely as possible.
        (r / 20.0).clamp(0.02, 0.1).max((area / 16e6).sqrt())
    }

    /// `placed` is the model after [`Model::place`].
    pub fn calculate(&self, op: &Op, placed: Option<&Mesh>) -> Result<Job, String> {
        let s = &self.stock;
        for (v, what) in [(s.width, tr("The block's width must be above 0")), (s.height, tr("The block's length must be above 0")), (s.thickness, tr("The block's thickness must be above 0")), (s.safe, tr("The safe height must be above 0"))] {
            if !v.is_finite() || v <= 0.0 {
                return Err(what.into());
            }
        }
        op.tool.validate()?;
        let t = &op.tool;
        let art = |k: &usize| -> Result<Vec<Region>, String> {
            let a = self.art.get(*k).ok_or(tr("Choose the artwork for this operation"))?;
            if a.face != op.face {
                return Err(say!("'{}' is on the other side of the block", a.name));
            }
            a.regions()
        };
        let deep = |start: f64, d: f64| if start >= 0.0 && d > 0.0 && (start + d).is_finite() { Ok(()) } else { Err(tr("The depth must be above 0").to_string()) };
        let thick = self.thickness_at(op.face);
        if thick <= 0.0 {
            return Err(tr("Facing the back leaves no material for the front").into());
        }
        let how = &op.how.checked();
        // Where a 3D toolpath may go; None for everywhere.
        let area = |mesh: &Mesh, over: f64| -> Result<Option<Vec<Region>>, String> {
            let wanted = match &how.area {
                Area::Block => return Ok(None),
                Area::Model => {
                    let (lo, hi) = mesh.bounds();
                    vec![vector::rect(lo[0], lo[1], hi[0] - lo[0], hi[1] - lo[1])]
                }
                Area::Art(k) => art(k)?,
            };
            let block = [vector::rect(-over, -over, s.width + 2.0 * over, s.height + 2.0 * over)];
            let a = vector::intersection(&wanted, &block);
            if a.is_empty() { Err(tr("The chosen area lies outside the block").into()) } else { Ok(Some(a)) }
        };
        let mut through = 0.0;
        let path = match &op.kind {
            OpKind::Facing { depth } => {
                deep(0.0, *depth)?;
                ops::facing(s.width, s.height, t, *depth, how, s.safe)
            }
            OpKind::Rough { angle, allowance } => {
                let mesh = placed.ok_or(tr("Load an STL model first"))?;
                let mut fat = t.clone();
                if t.shape == Shape::Flat {
                    fat.diameter += 2.0 * allowance; // keep clear of walls too
                }
                let tip = self.surface(mesh, self.resolution(t).max(0.1)).tip_map(&fat);
                // Small corners cost speed; the finishing allowance leaves room to smooth them.
                ops::rough(s.width, s.height, area(mesh, 0.0)?.as_deref(), &tip, t, *angle, *allowance, how, (allowance * 0.15).clamp(0.02, 0.08), s.safe)
            }
            OpKind::Finish { angle, overrun } => {
                let mesh = placed.ok_or(tr("Load an STL model first"))?;
                // Even at the corners the tool must stay partly over the blank, or it has nothing to follow.
                let over = overrun.clamp(0.0, t.radius() * 0.6);
                let surf = self.surface(mesh, self.resolution(t)).padded(over);
                let floor = surf.z.iter().copied().filter(|z| z.is_finite()).fold(f32::MAX, f32::min);
                let mut tip = surf.tip_map(t);
                tip.z.iter_mut().for_each(|z| *z = z.max(floor));
                ops::finish(s.width, s.height, over, area(mesh, over)?.as_deref(), &tip, t, *angle, how, 0.003, s.safe)
            }
            OpKind::Pocket { art: a, start, depth } => {
                deep(*start, *depth)?;
                ops::pocket(&art(a)?, t, *start, *depth, how, s.safe)?
            }
            OpKind::Profile { art: a, start, depth, side, tabs } => {
                deep(*start, *depth)?;
                through = 0.5;
                ops::profile(&art(a)?, t, *side, *start, *depth, *tabs, how, s.safe)?
            }
            OpKind::VCarve { art: a, start, max_depth } => {
                deep(*start, *max_depth)?;
                ops::vcarve(&art(a)?, t, *start, *max_depth, s.safe)?
            }
        };
        if path.moves.is_empty() {
            return Err(tr("There is nothing to cut here").into());
        }
        let deepest = path.moves.iter().map(|m| m.p[2]).fold(f64::MAX, f64::min);
        if deepest < -thick - through - 1e-6 {
            return Err(say!("This would cut {} mm below the block", format!("{:.1}", -deepest - thick)));
        }
        let mut at = [0.0, 0.0, path.safe];
        let mut length = 0.0;
        for m in &path.moves {
            if m.kind != ops::Kind::Rapid {
                length += (0..3).map(|i| (m.p[i] - at[i]).powi(2)).sum::<f64>().sqrt();
            }
            at = m.p;
        }
        Ok(Job { minutes: sim::minutes(&path, t), path, length, deepest })
    }
}
