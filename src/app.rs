//! The window: five steps on top, one panel on the left, the block in the middle.
use crate::{gcode, lang::{Language, say, tr}, listing::Listing, mesh::Mesh, ops::{Area, How, Kind, Pattern, Side, Tabs, Way}, player::Player, project::*, settings::{self, Settings, Start}, sim::Machine, tool::*, view::{Camera, View, view_step}, worker};
use eframe::egui::{self, Color32, RichText, Ui, vec2};
use std::{collections::HashSet, path::{Path, PathBuf}, sync::{Arc, mpsc}, time::{Duration, Instant}};

#[path = "viewer.rs"]
mod viewer;
use viewer::Viewer;

const BG: Color32 = Color32::from_rgb(28, 32, 34);
const PANEL: Color32 = Color32::from_rgb(38, 43, 45);
const RAISED: Color32 = Color32::from_rgb(52, 59, 61);
const INK: Color32 = Color32::from_rgb(232, 230, 223);
const SOFT: Color32 = Color32::from_rgb(163, 168, 164);
const ACCENT: Color32 = Color32::from_rgb(226, 160, 82);
const DARK: Color32 = Color32::from_rgb(30, 24, 16);
const CHOSEN: Color32 = Color32::from_rgb(120, 82, 38);
const BAD: Color32 = Color32::from_rgb(240, 128, 108);
const GOOD: Color32 = Color32::from_rgb(142, 196, 140);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Setup,
    Design,
    Toolpaths,
    Simulate,
    Export,
}

impl Step {
    const ALL: [Step; 5] = [Step::Setup, Step::Design, Step::Toolpaths, Step::Simulate, Step::Export];
    fn label(self) -> &'static str {
        [tr("Setup"), tr("Design"), tr("Toolpaths"), tr("Simulate"), tr("Export")][self as usize]
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Pick {
    None,
    Model(usize),
    Art(usize),
    Op(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tab {
    General,
    Materials,
    Machine,
}

enum Ask {
    Overwrite(PathBuf, Vec<(PathBuf, String)>),
    /// Files with hand edits: what to say about them, and all files.
    Edited(String, Vec<(String, String)>),
    Edit,
    DropEdits(usize),
    DeleteTool(usize),
    DeleteMaterial(usize),
    New,
    Open,
}

pub struct App {
    logo: egui::TextureHandle,
    pub project: Project,
    meshes: Vec<Option<Arc<Mesh>>>,
    mesh_id: u64,
    pub scene: Option<worker::Scene>,
    tx: mpsc::Sender<worker::Request>,
    rx: mpsc::Receiver<worker::Scene>,
    sent: Option<(Project, u64)>,
    changed: Option<(Project, Instant)>,
    step: Step,
    face: Face,
    pick: Pick,
    paths: bool,
    shown: f32,
    pub cam: Camera,
    view: Option<View>,
    drawn: Option<(Step, Pick, bool)>,
    /// Whether the user has found out how to turn the block over.
    turned: bool,
    /// Side the simulation was cutting in the last frame.
    cutting: Option<Face>,
    pub settings: Settings,
    /// Settings already on disk.
    settled: Settings,
    /// Open page of the settings window.
    pub setting: Option<Tab>,
    material: usize,
    /// Name being typed for a material while it is empty or already taken.
    naming: Option<String>,
    /// Material whose cutting values the tool library shows; None for the standard values.
    pub values_for: Option<String>,
    pub tools: Vec<Tool>,
    /// Where the library is kept, and what is already on disk there.
    pub tools_path: Option<PathBuf>,
    stored: Vec<Tool>,
    library: bool,
    tool: usize,
    fonts: Vec<String>,
    file: Option<PathBuf>,
    saved: Project,
    note: Option<(String, bool)>,
    ask: Option<Ask>,
    /// Margin around and material below the models for "Fit block".
    fit: [f64; 2],
    pub player: Option<Player>,
    /// The project and models the player belongs to.
    played: Option<(Project, u64)>,
    speed: f64,
    trail: bool,
    /// Time and path currently on the graphics card.
    framed: Option<f64>,
    trailed: Option<Option<usize>>,
    /// Operations left out of the export.
    skip: HashSet<usize>,
    /// File name being typed.
    renaming: Option<(usize, String)>,
    pub viewer: Option<Viewer>,
}

fn style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        let v = &mut s.visuals;
        *v = egui::Visuals::dark();
        v.panel_fill = PANEL;
        v.window_fill = PANEL;
        v.extreme_bg_color = Color32::from_rgb(25, 28, 30);
        v.override_text_color = Some(INK);
        v.selection.bg_fill = Color32::from_rgb(120, 82, 38);
        v.selection.stroke.color = INK;
        v.slider_trailing_fill = true;
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = 5.into();
            w.weak_bg_fill = RAISED;
            w.bg_fill = RAISED;
        }
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(68, 77, 79);
        s.spacing.item_spacing = vec2(8.0, 7.0);
        s.spacing.button_padding = vec2(10.0, 5.0);
        s.spacing.interact_size.y = 26.0;
        for (k, size) in [(egui::TextStyle::Body, 14.0), (egui::TextStyle::Button, 14.0), (egui::TextStyle::Heading, 18.0), (egui::TextStyle::Small, 12.0)] {
            s.text_styles.insert(k, egui::FontId::proportional(size));
        }
    });
}

fn time(min: f64) -> String {
    let s = (min * 60.0).round() as u64;
    if s >= 3600 { format!("{} h {:02} min", s / 3600, s % 3600 / 60) } else if s >= 60 { format!("{} min", (s + 30) / 60) } else { format!("{s} s") }
}

fn two(v: f64) -> String {
    format!("{v:.2}")
}

fn clock(s: f64) -> String {
    let s = s.max(0.0).round() as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

fn num(ui: &mut Ui, label: &str, v: &mut f64, range: std::ops::RangeInclusive<f64>, unit: &str) {
    ui.label(RichText::new(label).color(SOFT));
    let speed = if *range.end() > 5000.0 { 10.0 } else { 0.05 };
    ui.add_sized([110.0, 26.0], egui::DragValue::new(v).range(range).speed(speed).max_decimals(3).suffix(format!(" {unit}")));
    ui.end_row();
}

/// Like `num`, with a word in place of 0.
fn num_or(ui: &mut Ui, label: &str, v: &mut f64, range: std::ops::RangeInclusive<f64>, unit: &str, zero: &'static str) {
    ui.label(RichText::new(label).color(SOFT));
    let text = format!(" {unit}");
    let unit = if *v == 0.0 { "" } else { &text };
    ui.add_sized([110.0, 26.0], egui::DragValue::new(v).range(range).speed(0.05).suffix(unit).custom_formatter(move |n, _| if n == 0.0 { zero.into() } else { format!("{n:.3}").trim_end_matches('0').trim_end_matches('.').into() }));
    ui.end_row();
}

fn choice<T: Copy + PartialEq>(ui: &mut Ui, label: &str, v: &mut T, all: &[(T, String)]) {
    ui.label(RichText::new(label).color(SOFT));
    let now = all.iter().find(|a| a.0 == *v).map_or(tr("Please choose"), |a| &a.1);
    egui::ComboBox::from_id_salt(label).selected_text(now).width(150.0).truncate().show_ui(ui, |ui| {
        for (a, name) in all {
            ui.selectable_value(v, *a, name);
        }
    });
    ui.end_row();
}

/// How the tool moves: pattern, direction, area and the way into the material.
fn movement(ui: &mut Ui, kind: &mut OpKind, how: &mut How, arts: &[(usize, String)]) {
    if let OpKind::VCarve { .. } = kind {
        return; // follows the shape
    }
    title(ui, tr("Movement"));
    let (three, pocket, profile) = (kind.needs_model(), matches!(kind, OpKind::Pocket { .. }), matches!(kind, OpKind::Profile { .. }));
    grid(ui, "movement", |ui| {
        let s = |t: &str| t.to_string();
        let (climb, against) = ((Way::Climb, s(tr("Climb"))), (Way::Conventional, s(tr("Conventional"))));
        if profile {
            // Cut-outs run in one direction anyway.
            let mut way = if how.way == Way::Conventional { Way::Conventional } else { Way::Climb };
            choice(ui, tr("Cut direction"), &mut way, &[climb, against]);
            how.way = if way == Way::Conventional { way } else { Way::Both };
            num_or(ui, tr("Ramp angle"), &mut how.ramp, 0.0..=45.0, "°", tr("automatic"));
            return;
        }
        let mut all = vec![];
        if pocket {
            all.extend([(None, s(tr("Rings, shortest way"))), (Some(Pattern::Lines), s(tr("Lines, then walls")))]);
        } else {
            all.push((None, s(tr("Lines"))));
        }
        if three {
            all.push((Some(Pattern::Cross), s(tr("Crosswise"))));
        }
        all.extend([(Some(Pattern::RingsIn), s(tr("Rings, inwards"))), (Some(Pattern::RingsOut), s(tr("Rings, outwards")))]);
        choice(ui, tr("Pattern"), &mut how.pattern, &all);
        if matches!(how.pattern, Some(Pattern::Lines | Pattern::Cross)) || (how.pattern.is_none() && !pocket) {
            let angle = match kind { OpKind::Rough { angle, .. } | OpKind::Finish { angle, .. } => angle, _ => &mut how.angle };
            num(ui, tr("Line angle"), angle, 0.0..=180.0, "°");
        }
        choice(ui, tr("Cut direction"), &mut how.way, &[(Way::Both, s(tr("Either way"))), climb, against]);
        if three {
            let mut all = vec![(Area::Block, s(tr("Whole block"))), (Area::Model, s(tr("STL only")))];
            all.extend(arts.iter().map(|(k, n)| (Area::Art(*k), say!("Inside {}", n))));
            choice(ui, tr("Area"), &mut how.area, &all);
        }
        if pocket || matches!(kind, OpKind::Rough { .. }) {
            num_or(ui, tr("Ramp angle"), &mut how.ramp, 0.0..=45.0, "°", tr("straight down"));
        }
    });
    let lines = how.pattern.is_none_or(|p| matches!(p, Pattern::Lines | Pattern::Cross));
    if !profile && how.way != Way::Both && lines && !(pocket && how.pattern.is_none()) {
        hint(ui, tr("Cutting lines in one direction only takes longer, because the tool has to go back each time."));
    }
    if let Area::Art(_) = how.area {
        if three {
            hint(ui, tr("The middle of the tool stays inside the shape."));
        }
    }
}

fn grid(ui: &mut Ui, id: &str, f: impl FnOnce(&mut Ui)) {
    egui::Grid::new(("grid", id)).num_columns(2).min_col_width(118.0).spacing([10.0, 7.0]).show(ui, f);
}

fn title(ui: &mut Ui, s: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new(s).strong().color(ACCENT));
}

fn side_name(face: Face) -> &'static str {
    if face == Face::Back { tr("Back side") } else { tr("Front side") }
}

fn hint(ui: &mut Ui, s: impl Into<String>) {
    ui.label(RichText::new(s).color(SOFT));
}

fn shape_picker(ui: &mut Ui, t: &mut Tool) {
    ui.horizontal(|ui| {
        let (taper, v) = (Shape::TaperedBall { tip_radius: 0.5, half_angle: 5.0 }, Shape::V { angle: 90.0 });
        for (s, n) in [(Shape::Flat, tr("Flat")), (Shape::Ball, tr("Ball")), (taper, tr("Tapered")), (v, tr("V"))] {
            let on = std::mem::discriminant(&s) == std::mem::discriminant(&t.shape);
            if ui.selectable_label(on, n).clicked() && !on {
                t.shape = s;
            }
        }
    });
}

fn cutting_values(ui: &mut Ui, t: &mut Tool) {
    num(ui, tr("Stepover"), &mut t.stepover, 0.01..=100.0, "mm");
    num(ui, tr("Depth per pass"), &mut t.stepdown, 0.05..=100.0, "mm");
    num(ui, tr("Feed"), &mut t.feed, 1.0..=20000.0, "mm/min");
    num(ui, tr("Plunge feed"), &mut t.plunge, 1.0..=20000.0, "mm/min");
    num(ui, tr("Spindle"), &mut t.rpm, 1.0..=60000.0, tr("rpm"));
}

/// Reads the library. A damaged file is set aside, never overwritten.
pub fn load_tools(path: Option<&Path>) -> (Vec<Tool>, Option<String>) {
    let (tools, aside) = settings::read(path);
    (tools.unwrap_or_else(default_tools), aside.map(|a| say!("The tool library was damaged. It was kept as {} and replaced by the starter tools.", a)))
}

/// First of "name", "name 2", "name 3"... that is still free. Tools and materials are found by name.
fn free_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let mut out = name.to_string();
    let mut n = 2;
    while taken(&out) {
        out = format!("{name} {n}");
        n += 1;
    }
    out
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> App {
        let file = tools_file();
        if !file.as_deref().map(settings_file).is_some_and(|f| f.exists()) {
            Language::of_system().set();
        }
        Self::with_tools(cc, file)
    }

    pub fn with_tools(cc: &eframe::CreationContext, tools_path: Option<PathBuf>) -> App {
        style(&cc.egui_ctx);
        let ctx = cc.egui_ctx.clone();
        let (tx, rx) = worker::start(move || ctx.request_repaint());
        let (settings, reset) = Settings::load(tools_path.as_deref().map(settings_file).as_deref());
        let p = settings.new_project(None);
        let (tools, damaged) = load_tools(tools_path.as_deref());
        let i = eframe::icon_data::from_png_bytes(include_bytes!("../assets/logo-64.png")).expect("the logo is part of the program");
        let i = egui::ColorImage::from_rgba_unmultiplied([i.width as usize, i.height as usize], &i.rgba);
        App {
            logo: cc.egui_ctx.load_texture("logo", i, egui::TextureOptions::LINEAR),
            cam: Camera::fit(p.stock.width, p.stock.height, p.stock.thickness),
            saved: p.clone(), project: p, meshes: vec![], mesh_id: 0, scene: None, tx, rx, sent: None, changed: None,
            step: Step::Setup, face: Face::Front, pick: Pick::None, paths: true, shown: 1.0, view: None, drawn: None, turned: false, cutting: None,
            settled: settings.clone(), settings, setting: None, material: 0, naming: None, values_for: None,
            stored: tools.clone(), tools, tools_path, library: false, tool: 0,
            fonts: font_names(), file: None, note: reset.into_iter().chain(damaged).reduce(|a, b| a + "\n" + &b).map(|d| (d, true)), ask: None, fit: [0.0, 10.0],
            player: None, played: None, speed: 60.0, trail: false, framed: None, trailed: None, skip: HashSet::new(), renaming: None, viewer: None,
        }
    }

    pub fn set_language(&mut self, to: Language) {
        let from = Language::now();
        if to == from {
            return;
        }
        to.set();
        let rename = |s: &mut String| Settings::rename(from, to, s);
        self.settings.language = to;
        self.tools.iter_mut().for_each(|t| rename(&mut t.name));
        for p in [&mut self.project, &mut self.saved] {
            p.art.iter_mut().for_each(|a| rename(&mut a.name));
            for o in &mut p.ops {
                rename(&mut o.name);
                rename(&mut o.tool.name);
            }
        }
        for k in 0..self.settings.materials.len() {
            let mut m = self.settings.materials[k].clone();
            Settings::rename(from, to, &mut m.name);
            if !self.settings.materials.iter().any(|x| x.name == m.name) {
                self.change_material(k, m);
            }
        }
        self.values_for = None;
        self.naming = None;
        // Messages come from the calculation, so it has to run again.
        self.mesh_id += 1;
        self.note = None;
    }

    /// Every block that has its own copy of a material.
    fn stocks(&mut self) -> Vec<&mut Stock> {
        [&mut self.project.stock, &mut self.saved.stock].into_iter().chain(self.settings.start.as_mut().map(|s| &mut s.stock)).collect()
    }

    /// Edits a material of the list. Blocks made of it and cutting values for it change along.
    pub fn change_material(&mut self, k: usize, new: Material) {
        let old = std::mem::replace(&mut self.settings.materials[k], new.clone());
        for s in self.stocks() {
            if s.material.name == old.name {
                s.material = new.clone();
            }
        }
        if new.name != old.name {
            for t in &mut self.tools {
                if let Some(c) = t.own.remove(&old.name) {
                    t.own.insert(new.name.clone(), c);
                }
            }
        }
    }

    /// Makes the block of another material. Toolpaths with library values get the
    /// values for it; values set by hand stay.
    pub fn choose_material(&mut self, new: Material) {
        let old = std::mem::replace(&mut self.project.stock.material, new);
        let new = &self.project.stock.material.name;
        let (mut changed, mut kept) = (0, 0);
        for o in &mut self.project.ops {
            let Some(lib) = self.tools.iter().find(|t| t.name == o.tool.name) else { continue };
            let (before, after) = (lib.on(&old.name), lib.on(new));
            if before == after {
                continue;
            }
            if o.tool == before {
                o.tool = after;
                changed += 1;
            } else if o.tool != after {
                kept += 1;
            }
        }
        let mut text = vec![];
        if changed > 0 {
            text.push(say!("Toolpaths with new cutting values for {}: {}", new, changed));
        }
        if kept > 0 {
            text.push(say!("Toolpaths that keep their own values: {}", kept));
        }
        self.note = (!text.is_empty()).then(|| (text.join("\n"), false));
    }

    pub fn go(&mut self, step: Step) {
        if step != self.step {
            self.stop();
            self.skip.clear();
            self.renaming = None;
            self.close_viewer();
            self.pick = Pick::None;
            // Show the settings of the first item right away.
            if step == Step::Toolpaths {
                self.pick = self.project.ops.iter().position(|o| o.face == self.face).map_or(Pick::None, Pick::Op);
            }
            self.step = step;
        }
    }

    /// Turns the block over so that this side faces the viewer.
    pub fn turn_to(&mut self, face: Face) {
        if face != self.face {
            self.face = face;
            self.cam.turn(&self.project);
        }
    }

    pub fn face(&self) -> Face {
        self.face
    }

    pub fn load_model(&mut self, path: &Path) {
        match Mesh::load(path) {
            Ok(m) => {
                let s = &self.project.stock;
                let (lo, hi) = m.bounds();
                let (w, h) = (hi[0] - lo[0], hi[1] - lo[1]);
                let fill = if w > 0.0 && h > 0.0 { (s.width / w).min(s.height / h) } else { 1.0 };
                // The first model fills the block; more keep their own size if they fit.
                let scale = if self.project.models.is_empty() { fill } else { fill.min(1.0) };
                self.project.models.push(Model {
                    path: path.display().to_string(), turns: vec![], width: w.max(1e-3) * scale, height_z: 0.0,
                    top_gap: self.project.faced(Face::Front), center: [s.width / 2.0, s.height / 2.0],
                });
                self.meshes.push(Some(Arc::new(m)));
                self.mesh_id += 1;
                self.go(Step::Design);
                self.turn_to(Face::Front);
                self.pick = Pick::Model(self.project.models.len() - 1);
                self.note = None;
            }
            Err(e) => self.note = Some((e, true)),
        }
    }

    pub fn load_svg(&mut self, path: &Path) {
        match std::fs::read(path).map_err(|e| e.to_string()).and_then(|d| crate::vector::svg(&d).map(|r| (r, d))) {
            Ok((r, d)) => {
                let width = crate::vector::bounds(&r).map_or(50.0, |(a, b)| b[0] - a[0]);
                let name = path.file_stem().map_or("SVG".into(), |n| n.to_string_lossy().to_string());
                self.go(Step::Design);
                self.add_art(self.face, &name, Source::Svg { data: String::from_utf8_lossy(&d).into(), width });
                self.note = None;
            }
            Err(e) => self.note = Some((e, true)),
        }
    }

    pub fn open(&mut self, path: &Path) {
        let r = std::fs::read_to_string(path).map_err(|e| e.to_string()).and_then(|s| Project::open(&s));
        match r {
            Ok(p) => {
                self.stop();
                self.note = None;
                self.mesh_id += 1;
                self.meshes = p.models.iter().map(|m| Mesh::load(Path::new(&m.path)).map(Arc::new).map_err(|e| self.note = Some((e, true))).ok()).collect();
                self.cam = Camera::fit(p.stock.width, p.stock.height, p.stock.thickness);
                self.saved = p.clone();
                self.project = p;
                self.file = Some(path.into());
                self.step = Step::Setup;
                self.pick = Pick::None;
            }
            Err(e) => self.note = Some((e, true)),
        }
    }

    /// Adds an operation with a sensible tool from the library.
    pub fn add_op(&mut self, face: Face, mut kind: OpKind) {
        let want = |t: &&Tool| match kind {
            OpKind::VCarve { .. } => matches!(t.shape, Shape::V { .. }),
            OpKind::Finish { .. } => matches!(t.shape, Shape::Ball | Shape::TaperedBall { .. }),
            OpKind::Pocket { .. } | OpKind::Profile { .. } => t.shape == Shape::Flat && t.diameter < 4.0,
            _ => t.shape == Shape::Flat,
        };
        let tool = self.tools.iter().find(want).or(self.tools.first()).cloned().unwrap_or_else(|| default_tools().remove(0)).on(&self.project.stock.material.name);
        let faced = self.project.faced(face);
        if let OpKind::Pocket { start, .. } | OpKind::Profile { start, .. } | OpKind::VCarve { start, .. } = &mut kind {
            *start = faced;
        }
        // Facing always comes first on its side.
        let n = self.project.ops.len();
        let at = if matches!(kind, OpKind::Facing { .. }) { self.project.ops.iter().position(|o| o.face == face).unwrap_or(n) } else { n };
        self.project.ops.insert(at, Op::new(kind.label(), face, tool, kind));
        self.go(Step::Toolpaths);
        self.turn_to(face);
        self.pick = Pick::Op(at);
    }

    pub fn add_art(&mut self, face: Face, name: &str, source: Source) -> usize {
        let s = &self.project.stock;
        self.project.art.push(Art { name: name.into(), face, source, center: [s.width / 2.0, s.height / 2.0], angle: 0.0 });
        self.go(Step::Design);
        self.turn_to(face);
        self.pick = Pick::Art(self.project.art.len() - 1);
        self.project.art.len() - 1
    }

    fn remove_art(&mut self, k: usize) {
        self.project.art.remove(k);
        self.project.ops.retain(|o| !matches!(o.kind, OpKind::Pocket { art, .. } | OpKind::Profile { art, .. } | OpKind::VCarve { art, .. } if art == k));
        for o in &mut self.project.ops {
            if let OpKind::Pocket { art, .. } | OpKind::Profile { art, .. } | OpKind::VCarve { art, .. } = &mut o.kind {
                *art -= usize::from(*art > k);
            }
            if let Area::Art(a) = &mut o.how.area {
                // Without its shape a toolpath must not spread over the whole block by itself.
                *a = if *a == k { usize::MAX } else { *a - usize::from(*a > k && *a != usize::MAX) };
            }
        }
        self.pick = Pick::None;
    }

    /// Results are only valid for the exact project they came from.
    pub fn current(&self) -> Option<&worker::Scene> {
        self.scene.as_ref().filter(|s| s.project.same_work(&self.project) && s.mesh_id == self.mesh_id)
    }

    fn sync(&mut self, ctx: &egui::Context) {
        while let Ok(s) = self.rx.try_recv() {
            self.scene = Some(s);
            self.drawn = None;
        }
        if self.sent.as_ref().is_some_and(|s| s.0.same_work(&self.project) && s.1 == self.mesh_id) {
            self.changed = None;
            return;
        }
        // Wait for a short pause, so dragging a number stays smooth.
        let since = match &self.changed {
            Some((p, t)) if p.same_work(&self.project) => *t,
            _ => {
                let now = Instant::now();
                self.changed = Some((self.project.clone(), now));
                now
            }
        };
        let pause = Duration::from_millis(180);
        if since.elapsed() >= pause {
            self.changed = None;
            self.sent = Some((self.project.clone(), self.mesh_id));
            let _ = self.tx.send(worker::Request { project: self.project.clone(), meshes: self.meshes.clone(), mesh_id: self.mesh_id });
        } else {
            ctx.request_repaint_after(pause - since.elapsed());
        }
    }

    /// Operation indices in working order: back side first.
    fn order(&self) -> Vec<usize> {
        let on = |f| move |k: &usize| self.project.ops[*k].face == f;
        let n = self.project.ops.len();
        (0..n).filter(on(Face::Back)).chain((0..n).filter(on(Face::Front))).collect()
    }

    fn file_name(&self, place: usize, k: usize) -> String {
        let op = &self.project.ops[k];
        let side = if op.face == Face::Back { tr("back") } else { tr("front") };
        let clean: String = gcode::plain(&op.name).chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
        let own = clean_name(&op.file, &self.project.post.extension);
        if own.is_empty() { format!("{:02}_{side}_{clean}", place + 1) } else { own }
    }

    /// File name of an operation, without the extension.
    fn name_of(&self, k: usize) -> String {
        self.file_name(self.order().iter().position(|o| *o == k).unwrap_or(0), k)
    }

    /// Gives the exported file its own name. Empty goes back to the automatic one.
    pub fn rename_file(&mut self, k: usize, name: &str) {
        self.project.ops[k].file = clean_name(name, &self.project.post.extension);
    }

    /// One file per chosen operation, numbered in working order.
    pub fn gcode_files(&self) -> Result<Vec<(String, String)>, String> {
        Ok(self.checked_files()?.0)
    }

    /// The files, and a line of text for each one that was edited by hand.
    fn checked_files(&self) -> Result<(Vec<(String, String)>, Vec<String>), String> {
        let scene = self.current().ok_or(tr("Still calculating, please wait a moment"))?;
        let (mut out, mut edited): (Vec<(String, String)>, _) = (vec![], vec![]);
        for (n, k) in self.order().into_iter().enumerate().filter(|(_, k)| !self.skip.contains(k)) {
            let op = &self.project.ops[k];
            let job = scene.jobs[k].as_ref().map_err(|e| format!("{}: {e}", op.name))?;
            let name = self.file_name(n, k);
            let text = if op.edits.is_some() {
                let l = Listing::new(&self.project, op, &job.path, &name).map_err(|e| format!("{name}: {e}"))?;
                if l.stale {
                    return Err(say!("{}: the toolpath has changed since you edited its G-code. View the G-code to sort this out.", name));
                }
                edited.push(std::iter::once(format!("{name}: {}", say!("Lines edited by hand: {}", l.edited))).chain(l.warnings.iter().cloned()).collect::<Vec<_>>().join("\n"));
                l.text(self.project.post.crlf)
            } else {
                self.project.gcode(op, &job.path, &name)?
            };
            let file = format!("{name}.{}", self.project.post.extension);
            // Mac and Windows do not tell capital letters apart.
            if out.iter().any(|f| f.0.eq_ignore_ascii_case(&file)) {
                return Err(say!("Two files are called {}. Rename one of them.", file));
            }
            out.push((file, text));
        }
        if out.is_empty() { Err(tr("Choose at least one toolpath").into()) } else { Ok((out, edited)) }
    }

    fn write_files(&mut self, dir: &Path, files: &[(PathBuf, String)]) {
        self.note = Some(match files.iter().try_for_each(|(p, s)| std::fs::write(p, s)) {
            Ok(()) => (say!("Saved {} files to {}", files.len(), dir.display()), false),
            Err(e) => (say!("Could not save the G-code: {}", e), true),
        });
    }

    fn export(&mut self) {
        match self.checked_files() {
            Err(e) => self.note = Some((e, true)),
            Ok((files, edited)) if edited.is_empty() => self.choose_folder(files),
            Ok((files, edited)) => self.ask = Some(Ask::Edited(edited.join("\n\n"), files)),
        }
    }

    fn choose_folder(&mut self, files: Vec<(String, String)>) {
        if let Some(dir) = rfd::FileDialog::new().set_title(tr("Choose a folder for the toolpaths")).pick_folder() {
            let files: Vec<_> = files.into_iter().map(|(n, s)| (dir.join(n), s)).collect();
            if files.iter().any(|f| f.0.exists()) {
                self.ask = Some(Ask::Overwrite(dir, files));
            } else {
                self.write_files(&dir, &files);
            }
        }
    }

    fn save(&mut self) {
        let path = self.file.clone().or_else(|| rfd::FileDialog::new().add_filter(tr("justCNC project"), &["justcnc"]).set_file_name("project.justcnc").save_file());
        if let Some(p) = path {
            match std::fs::write(&p, self.project.save()) {
                Ok(()) => {
                    self.saved = self.project.clone();
                    self.note = Some((say!("Saved {}", p.display()), false));
                    self.file = Some(p);
                }
                Err(e) => self.note = Some((say!("Could not save the project: {}", e), true)),
            }
        }
    }

    fn new_project(&mut self) {
        self.stop();
        self.renaming = None;
        self.close_viewer();
        self.project = self.settings.new_project(Some(&self.project.post));
        let s = &self.project.stock;
        self.cam = Camera::fit(s.width, s.height, s.thickness);
        self.face = Face::Front;
        self.saved = self.project.clone();
        self.meshes.clear();
        self.mesh_id += 1;
        self.file = None;
        self.step = Step::Setup;
        self.pick = Pick::None;
        self.note = None;
    }

    fn open_dialog(&mut self) {
        if let Some(p) = rfd::FileDialog::new().add_filter(tr("justCNC project"), &["justcnc"]).pick_file() {
            self.open(&p);
        }
    }

    fn top(&mut self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            ui.add(egui::Image::new(&self.logo).fit_to_exact_size(vec2(32.0, 32.0)));
            let dirty = self.project != self.saved;
            ui.menu_button(tr("File"), |ui| {
                if ui.button(tr("New")).clicked() {
                    ui.close();
                    if dirty { self.ask = Some(Ask::New) } else { self.new_project() }
                }
                if ui.button(tr("Open…")).clicked() {
                    ui.close();
                    if dirty { self.ask = Some(Ask::Open) } else { self.open_dialog() }
                }
                if ui.button(tr("Save")).clicked() {
                    ui.close();
                    self.save();
                }
            });
            if dirty {
                hint(ui, tr("Not saved"));
            }
            // The steps sit in the middle of the window.
            let (w, gap) = (124.0, 6.0);
            let whole = w * 5.0 + gap * 4.0;
            let start = (ui.max_rect().center().x - whole / 2.0).max(ui.cursor().left());
            ui.add_space(start - ui.cursor().left());
            ui.spacing_mut().item_spacing.x = gap;
            for s in Step::ALL {
                let on = s == self.step;
                let text = RichText::new(s.label()).size(15.0).color(if on { DARK } else { INK });
                let b = egui::Button::new(if on { text.strong() } else { text }).fill(if on { ACCENT } else { RAISED });
                if ui.add_sized([w, 32.0], b).clicked() {
                    self.go(s);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(tr("Tool library")).clicked() {
                    self.library = !self.library;
                    self.values_for = None;
                    self.setting = None;
                }
                if ui.button(tr("Settings")).clicked() {
                    self.setting = if self.setting.is_some() { None } else { Some(Tab::General) };
                    self.library = false;
                }
                if self.current().is_none() {
                    ui.spinner();
                }
            });
        });
    }

    fn row(ui: &mut Ui, on: bool, name: &str, detail: &str, color: Color32) -> bool {
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), egui::Sense::click());
        let r = r.on_hover_cursor(egui::CursorIcon::PointingHand);
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
        let fill = if on { RAISED } else if r.hovered() { Color32::from_rgb(45, 51, 53) } else { Color32::TRANSPARENT };
        let p = ui.painter().with_clip_rect(rect);
        p.rect_filled(rect, 6.0, fill);
        if on {
            p.rect_filled(egui::Rect::from_min_size(rect.min + vec2(0.0, 8.0), vec2(3.0, 26.0)), 1.5, ACCENT);
        }
        p.text(rect.min + vec2(12.0, 5.0), egui::Align2::LEFT_TOP, name, egui::FontId::proportional(14.0), INK);
        p.text(rect.min + vec2(12.0, 23.0), egui::Align2::LEFT_TOP, detail, egui::FontId::proportional(12.0), color);
        r.clicked()
    }

    fn panel(&mut self, ui: &mut Ui) {
        let next = Step::ALL.get(self.step as usize + 1).copied();
        let mut foot = if next.is_some() { 44.0 } else { 4.0 };
        if let Some((n, _)) = &self.note {
            foot += 22.0 + 18.0 * (n.len() as f32 / 38.0).floor();
        }
        egui::ScrollArea::vertical().max_height(ui.available_height() - foot).auto_shrink([false, false]).show(ui, |ui| match self.step {
            Step::Setup => self.setup(ui),
            Step::Design => self.design(ui),
            Step::Toolpaths => self.toolpaths(ui),
            Step::Simulate => self.simulation(ui),
            Step::Export => self.output(ui),
        });
        if let Some((n, bad)) = &self.note {
            ui.label(RichText::new(n).color(if *bad { BAD } else { GOOD }));
        }
        if let Some(s) = next {
            let b = egui::Button::new(say!("Next: {}", s.label()));
            if ui.add_sized([ui.available_width(), 34.0], b).clicked() {
                self.go(s);
            }
        }
    }

    // ---- 1 Setup

    fn setup(&mut self, ui: &mut Ui) {
        title(ui, tr("Material block"));
        let old = self.project.stock.clone();
        let (mut edit, mut chosen) = (false, None);
        let s = &mut self.project.stock;
        grid(ui, "block", |ui| {
            num(ui, tr("Width X"), &mut s.width, 1.0..=3000.0, "mm");
            num(ui, tr("Length Y"), &mut s.height, 1.0..=3000.0, "mm");
            num(ui, tr("Thickness Z"), &mut s.thickness, 0.5..=300.0, "mm");
            hint(ui, tr("Material"));
            egui::ComboBox::from_id_salt("material").selected_text(&s.material.name).width(110.0).height(420.0).truncate().show_ui(ui, |ui| {
                for m in &self.settings.materials {
                    if ui.selectable_label(s.material.name == m.name, &m.name).clicked() && s.material != *m {
                        chosen = Some(m.clone());
                    }
                }
                ui.separator();
                edit = ui.button(tr("Edit materials…")).clicked();
            }).response.on_hover_text(tr("Sets the look of the block and the cutting values you gave your tools for it"));
            ui.end_row();
        });
        if edit {
            self.material = self.settings.materials.iter().position(|m| m.name == s.material.name).unwrap_or(0);
            self.naming = None;
            self.setting = Some(Tab::Materials);
            self.library = false;
        }
        // Keep everything centred when the block changes.
        let (dx, dy) = ((s.width - old.width) / 2.0, (s.height - old.height) / 2.0);
        if let Some(m) = chosen {
            self.choose_material(m);
        }
        let centers = self.project.models.iter_mut().map(|m| &mut m.center).chain(self.project.art.iter_mut().map(|a| &mut a.center));
        centers.for_each(|c| *c = [c[0] + dx, c[1] + dy]);
        let bounds = self.current().and_then(|s| s.placed.as_ref()).map(|m| m.bounds());
        if !self.project.models.is_empty() {
            ui.collapsing(tr("Fit block to STL"), |ui| {
                grid(ui, "fit", |ui| {
                    num(ui, tr("Margin around"), &mut self.fit[0], 0.0..=500.0, "mm");
                    num(ui, tr("Material below"), &mut self.fit[1], 0.0..=300.0, "mm");
                });
                if ui.add_enabled(bounds.is_some(), egui::Button::new(tr("Fit block"))).clicked() {
                    let (lo, hi) = bounds.unwrap();
                    self.fit_block(lo, hi);
                }
            });
        }

        title(ui, tr("Orientation"));
        hint(ui, tr("To reach the back, turn the block over:"));
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.project.flip, Flip::LeftRight, tr("Left to right"));
            ui.selectable_value(&mut self.project.flip, Flip::FrontBack, tr("Front to back"));
        });
        if self.project.thickness_at(Face::Front) < self.project.stock.thickness {
            hint(ui, say!("Cut the back first. Facing it leaves {} mm for the front.", two(self.project.thickness_at(Face::Front))));
        }

        title(ui, if self.face == Face::Front { tr("Zero point, front side") } else { tr("Zero point, back side") });
        self.zero(ui);
        ui.add_space(8.0);
        ui.collapsing(tr("More"), |ui| {
            let k = self.face as usize;
            grid(ui, "more", |ui| {
                num(ui, tr("Zero shift X"), &mut self.project.zero[k].shift[0], -3000.0..=3000.0, "mm");
                num(ui, tr("Zero shift Y"), &mut self.project.zero[k].shift[1], -3000.0..=3000.0, "mm");
                num(ui, tr("Safe height"), &mut self.project.stock.safe, 1.0..=100.0, "mm");
            });
            let mine = self.project.zero[k];
            let other = &mut self.project.zero[1 - k];
            if ui.add_enabled(*other != mine, egui::Button::new(tr("Same zero on the other side"))).clicked() {
                *other = mine;
            }
            if ui.button(tr("Reset view")).clicked() {
                self.cam = Camera::fit(self.project.stock.width, self.project.stock.height, self.project.stock.thickness);
            }
        });
    }

    fn zero(&mut self, ui: &mut Ui) {
        let z = &mut self.project.zero[self.face as usize];
        egui::Grid::new("anchor").spacing([6.0, 6.0]).show(ui, |ui| {
            for y in [2u8, 1, 0] {
                for x in 0..3u8 {
                    let on = z.anchor == [x, y];
                    let name = Zero { anchor: [x, y], ..Default::default() }.label();
                    let name = name.split(',').next().unwrap_or_default().to_string();
                    let (rect, r) = ui.allocate_exact_size(vec2(48.0, 34.0), egui::Sense::click());
                    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, &name));
                    let fill = if on { CHOSEN } else if r.hovered() { Color32::from_rgb(68, 77, 79) } else { RAISED };
                    ui.painter().rect_filled(rect, 5.0, fill);
                    ui.painter().circle_filled(rect.center(), if on { 6.0 } else { 3.0 }, if on { ACCENT } else { SOFT });
                    if r.on_hover_text(name).clicked() {
                        z.anchor = [x, y];
                    }
                }
                ui.end_row();
            }
        });
        ui.horizontal(|ui| {
            hint(ui, tr("Z0 on"));
            ui.selectable_value(&mut z.z, ZeroZ::Top, tr("Block top"));
            ui.selectable_value(&mut z.z, ZeroZ::Bed, tr("Machine bed"));
        });
        if z.z == ZeroZ::Bed {
            hint(ui, say!("The block must be exactly {} mm thick here.", two(self.project.thickness_at(self.face))));
        }
    }

    /// Sizes the block around the placed models. Front artwork moves along with them.
    pub fn fit_block(&mut self, lo: crate::P3, hi: crate::P3) {
        let up = |v: f64| (v * 100.0 - 1e-3).ceil() / 100.0;
        let (margin, below) = (self.fit[0], self.fit[1]);
        let p = &mut self.project;
        let old = [p.stock.width, p.stock.height];
        p.stock.width = up(hi[0] - lo[0] + 2.0 * margin).max(1.0);
        p.stock.height = up(hi[1] - lo[1] + 2.0 * margin).max(1.0);
        p.stock.thickness = up(-lo[2] + below + p.faced(Face::Back)).max(0.5);
        let new = [p.stock.width, p.stock.height];
        let shift = [0, 1].map(|k| (new[k] - lo[k] - hi[k]) / 2.0);
        p.models.iter_mut().for_each(|m| m.center = [m.center[0] + shift[0], m.center[1] + shift[1]]);
        for a in &mut p.art {
            let d = if a.face == Face::Front { shift } else { [(new[0] - old[0]) / 2.0, (new[1] - old[1]) / 2.0] };
            a.center = [a.center[0] + d[0], a.center[1] + d[1]];
        }
        self.cam = Camera::fit(new[0], new[1], self.project.stock.thickness);
    }

    // ---- 2 Design

    fn design(&mut self, ui: &mut Ui) {
        title(ui, tr("Add"));
        ui.horizontal_wrapped(|ui| {
            if ui.button("STL…").clicked() {
                for p in rfd::FileDialog::new().add_filter(tr("STL model"), &["stl", "STL"]).pick_files().unwrap_or_default() {
                    self.load_model(&p);
                }
            }
            if ui.button("SVG…").clicked() {
                for p in rfd::FileDialog::new().add_filter("SVG", &["svg", "SVG"]).pick_files().unwrap_or_default() {
                    self.load_svg(&p);
                }
            }
            if ui.button(tr("Text")).clicked() {
                let font = ["Avenir Next", "Helvetica Neue", "DejaVu Sans"].iter().find(|f| self.fonts.iter().any(|x| x == *f)).map(|s| s.to_string()).or(self.fonts.first().cloned()).unwrap_or_default();
                self.add_art(self.face, tr("Text"), Source::Text { text: tr("Summit").into(), font, cap: 10.0 });
            }
            if ui.button(tr("Rectangle")).clicked() {
                self.add_art(self.face, tr("Rectangle"), Source::Rect { w: 40.0, h: 30.0 });
            }
            if ui.button(tr("Circle")).clicked() {
                self.add_art(self.face, tr("Circle"), Source::Circle { d: 30.0 });
            }
        });
        hint(ui, tr("New items go on the side facing you."));
        if self.project.models.is_empty() && self.project.art.is_empty() {
            hint(ui, tr("Nothing yet. You can also drop STL and SVG files on the window."));
        }
        for face in [Face::Front, Face::Back] {
            let models = if face == Face::Front { self.project.models.len() } else { 0 };
            if models == 0 && !self.project.art.iter().any(|a| a.face == face) {
                continue;
            }
            title(ui, side_name(face));
            for k in 0..models {
                let m = &self.project.models[k];
                let name = Path::new(&m.path).file_name().map_or(tr("Model").into(), |n| n.to_string_lossy().to_string());
                let found = self.meshes.get(k).is_some_and(|m| m.is_some());
                let (d, c) = if found { (say!("STL, {} mm wide", format!("{:.1}", m.width)), SOFT) } else { (tr("STL file not found").into(), BAD) };
                if Self::row(ui, self.pick == Pick::Model(k), &name, &d, c) {
                    self.pick = Pick::Model(k);
                    self.turn_to(face);
                }
            }
            for k in 0..self.project.art.len() {
                let a = &self.project.art[k];
                if a.face != face {
                    continue;
                }
                let d = match &a.source {
                    Source::Text { font, cap, .. } => say!("Text, {}, {} mm", font, cap),
                    Source::Svg { width, .. } => say!("SVG, {} mm wide", format!("{width:.1}")),
                    Source::Rect { w, h } => say!("Rectangle, {} × {} mm", w, h),
                    Source::Circle { d } => say!("Circle, {} mm", d),
                };
                if Self::row(ui, self.pick == Pick::Art(k), &a.name, &d, SOFT) {
                    self.pick = Pick::Art(k);
                    self.turn_to(face);
                }
            }
        }
        match self.pick {
            Pick::Model(k) if k < self.project.models.len() => self.model_panel(ui, k),
            Pick::Art(k) if k < self.project.art.len() => self.art_panel(ui, k),
            _ => {}
        }
    }

    fn model_panel(&mut self, ui: &mut Ui, k: usize) {
        title(ui, tr("Size and position"));
        let s = self.project.stock.clone();
        let m = &mut self.project.models[k];
        grid(ui, "model", |ui| {
            num(ui, tr("Width X"), &mut m.width, 0.1..=3000.0, "mm");
            num(ui, tr("Height Z"), &mut m.height_z, 0.0..=300.0, "mm");
            num(ui, tr("Peak below top"), &mut m.top_gap, 0.0..=300.0, "mm");
            num(ui, tr("Centre X"), &mut m.center[0], -3000.0..=3000.0, "mm");
            num(ui, tr("Centre Y"), &mut m.center[1], -3000.0..=3000.0, "mm");
        });
        hint(ui, tr("Height 0 keeps the proportions."));
        ui.horizontal(|ui| {
            hint(ui, tr("Turn 90°"));
            for (a, n) in ["X", "Y", "Z"].iter().enumerate() {
                if ui.button(*n).clicked() {
                    m.turns.push(a);
                }
            }
        });
        ui.horizontal(|ui| {
            if ui.button(tr("Centre")).clicked() {
                self.project.models[k].center = [s.width / 2.0, s.height / 2.0];
            }
            if ui.button(tr("Remove")).clicked() {
                self.project.models.remove(k);
                self.meshes.remove(k);
                self.mesh_id += 1;
                self.pick = Pick::None;
            }
        });
        self.warnings(ui);
    }

    fn art_panel(&mut self, ui: &mut Ui, k: usize) {
        title(ui, tr("Size and position"));
        let s = self.project.stock.clone();
        let a = &mut self.project.art[k];
        if let Source::Text { text, font, .. } = &mut a.source {
            ui.add(egui::TextEdit::multiline(text).desired_rows(2).desired_width(270.0));
            egui::ComboBox::from_id_salt("font").selected_text(font.as_str()).width(270.0).height(320.0).show_ui(ui, |ui| {
                for f in &self.fonts {
                    ui.selectable_value(font, f.clone(), f);
                }
            });
        }
        grid(ui, "art", |ui| {
            match &mut a.source {
                Source::Text { cap, .. } => num(ui, tr("Capital height"), cap, 0.5..=500.0, "mm"),
                Source::Svg { width, .. } => num(ui, tr("Width"), width, 0.5..=3000.0, "mm"),
                Source::Rect { w, h } => {
                    num(ui, tr("Width"), w, 0.1..=3000.0, "mm");
                    num(ui, tr("Length"), h, 0.1..=3000.0, "mm");
                }
                Source::Circle { d } => num(ui, tr("Diameter"), d, 0.1..=3000.0, "mm"),
            }
            num(ui, tr("Centre X"), &mut a.center[0], -3000.0..=3000.0, "mm");
            num(ui, tr("Centre Y"), &mut a.center[1], -3000.0..=3000.0, "mm");
            num(ui, tr("Rotation"), &mut a.angle, -360.0..=360.0, "°");
            hint(ui, tr("Name"));
            ui.add(egui::TextEdit::singleline(&mut a.name).desired_width(110.0));
            ui.end_row();
        });
        if let Err(e) = a.regions() {
            ui.label(RichText::new(e).color(BAD));
        }
        ui.horizontal(|ui| {
            if ui.button(tr("Centre")).clicked() {
                self.project.art[k].center = [s.width / 2.0, s.height / 2.0];
            }
            if ui.button(tr("Remove")).on_hover_text(tr("Also removes toolpaths that use it")).clicked() {
                self.remove_art(k);
            }
        });
    }

    // ---- 3 Toolpaths

    /// All toolpaths, back side first because that is cut first.
    fn op_rows(&mut self, ui: &mut Ui) {
        let mut side = None;
        for k in self.order() {
            let o = &self.project.ops[k];
            let face = o.face;
            if side != Some(face) {
                side = Some(face);
                title(ui, side_name(face));
            }
            let (d, c) = match self.current().and_then(|s| s.jobs.get(k)) {
                Some(Ok(j)) => (format!("{} · {}", o.tool.name, time(j.minutes)), SOFT),
                Some(Err(e)) => (e.clone(), BAD),
                None => (say!("{} · calculating", o.tool.name), SOFT),
            };
            if Self::row(ui, self.pick == Pick::Op(k), &o.name, &d, c) {
                self.pick = Pick::Op(k);
                self.turn_to(face);
            }
        }
    }

    fn toolpaths(&mut self, ui: &mut Ui) {
        self.op_rows(ui);
        let face = self.face;
        let mut add = None;
        ui.add_space(6.0);
        hint(ui, tr("New items go on the side facing you."));
        ui.menu_button(tr("+ Add toolpath"), |ui| {
            let art = self.project.art.iter().rposition(|a| a.face == face);
            let stl = self.meshes.iter().any(|m| m.is_some());
            let mut item = |on: bool, kind: OpKind, what: &str, why: &str| {
                if ui.add_enabled(on, egui::Button::new(kind.label())).on_hover_text(what).on_disabled_hover_text(why).clicked() {
                    add = Some(kind);
                    ui.close();
                }
            };
            item(true, OpKind::Facing { depth: 1.0 }, tr("Flattens the top of the block"), "");
            if face == Face::Front {
                let why = tr("Add an STL in Design first");
                item(stl, OpKind::Rough { angle: 90.0, allowance: 0.5 }, tr("Removes most material around the STL"), why);
                item(stl, OpKind::Finish { angle: 90.0, overrun: 0.0 }, tr("Fine pass over the STL surface"), why);
            }
            let (on, art, why) = (art.is_some(), art.unwrap_or(0), tr("Add an SVG, text or shape in Design first"));
            item(on, OpKind::VCarve { art, start: 0.0, max_depth: 2.0 }, tr("Engraves with a V-bit"), why);
            item(on, OpKind::Pocket { art, start: 0.0, depth: 3.0 }, tr("Clears the inside to a flat floor"), why);
            let depth = self.project.thickness_at(face);
            item(on, OpKind::Profile { art, start: 0.0, depth, side: Side::Outside, tabs: Tabs { count: 4, width: 6.0, height: 2.0 } }, tr("Cuts along the outline"), why);
        });
        if let Some(k) = add {
            self.add_op(face, k);
        }
        match self.pick {
            Pick::Op(k) if k < self.project.ops.len() => self.op_panel(ui, k),
            _ => {}
        }
        self.warnings(ui);
    }

    fn op_panel(&mut self, ui: &mut Ui, k: usize) {
        let info = self.current().and_then(|s| s.jobs.get(k).cloned());
        let arts: Vec<(usize, String)> = self.project.art.iter().enumerate().filter(|(_, a)| a.face == self.project.ops[k].face).map(|(i, a)| (i, a.name.clone())).collect();
        let op = &mut self.project.ops[k];
        title(ui, op.kind.label());
        let how = &mut op.how;
        if let OpKind::Pocket { art, .. } | OpKind::Profile { art, .. } | OpKind::VCarve { art, .. } = &mut op.kind {
            let name = arts.iter().find(|a| a.0 == *art).map_or(tr("Choose artwork"), |a| &a.1);
            egui::ComboBox::from_id_salt("opart").selected_text(name).width(270.0).show_ui(ui, |ui| {
                for (i, n) in &arts {
                    ui.selectable_value(art, *i, n);
                }
            });
        }
        grid(ui, "op", |ui| match &mut op.kind {
            OpKind::Facing { depth } => {
                num(ui, tr("Start depth"), &mut how.start, 0.0..=300.0, "mm");
                num(ui, tr("Depth"), depth, 0.01..=50.0, "mm");
            }
            OpKind::Rough { allowance, .. } => {
                num(ui, tr("Start depth"), &mut how.start, 0.0..=300.0, "mm");
                num_or(ui, tr("Deepest cut"), &mut how.limit, 0.0..=300.0, "mm", tr("no limit"));
                num(ui, tr("Leave for finish"), allowance, 0.0..=10.0, "mm");
            }
            OpKind::Finish { overrun, .. } => {
                num_or(ui, tr("Deepest cut"), &mut how.limit, 0.0..=300.0, "mm", tr("no limit"));
                num(ui, tr("Leave on surface"), &mut how.leave, 0.0..=10.0, "mm");
                num(ui, tr("Run past edge"), overrun, 0.0..=5.0, "mm");
            }
            OpKind::Pocket { start, depth, .. } => {
                num(ui, tr("Start depth"), start, 0.0..=300.0, "mm");
                num(ui, tr("Pocket depth"), depth, 0.01..=300.0, "mm");
                num(ui, tr("Leave on walls"), &mut how.leave, 0.0..=10.0, "mm");
                num_or(ui, tr("Last pass"), &mut how.last, 0.0..=5.0, "mm", tr("none"));
            }
            OpKind::VCarve { start, max_depth, .. } => {
                num(ui, tr("Start depth"), start, 0.0..=300.0, "mm");
                num(ui, tr("Deepest cut"), max_depth, 0.01..=50.0, "mm");
            }
            OpKind::Profile { start, depth, side, tabs, .. } => {
                num(ui, tr("Start depth"), start, 0.0..=300.0, "mm");
                num(ui, tr("Cut depth"), depth, 0.01..=300.0, "mm");
                hint(ui, tr("Side"));
                ui.horizontal(|ui| {
                    for (s, n) in [(Side::Outside, tr("Outside")), (Side::Inside, tr("Inside")), (Side::On, tr("On"))] {
                        ui.selectable_value(side, s, n);
                    }
                });
                ui.end_row();
                hint(ui, tr("Holding tabs"));
                ui.add_sized([110.0, 26.0], egui::DragValue::new(&mut tabs.count).range(0..=50));
                ui.end_row();
                num(ui, tr("Tab width"), &mut tabs.width, 0.5..=50.0, "mm");
                num(ui, tr("Tab height"), &mut tabs.height, 0.1..=50.0, "mm");
                if *side != Side::On {
                    num(ui, tr("Leave on walls"), &mut how.leave, 0.0..=10.0, "mm");
                    num_or(ui, tr("Last pass"), &mut how.last, 0.0..=5.0, "mm", tr("none"));
                }
            }
        });
        if let OpKind::Profile { side, tabs, .. } = &op.kind {
            if how.last > 0.0 && *side != Side::On && tabs.count == 0 {
                hint(ui, tr("Without holding tabs the part is already loose when the last pass starts."));
            }
        }
        movement(ui, &mut op.kind, how, &arts);

        title(ui, tr("Tool"));
        let t = &mut op.tool;
        let wood = &self.project.stock.material.name;
        egui::ComboBox::from_id_salt("tool").selected_text(&t.name).width(270.0).height(320.0).show_ui(ui, |ui| {
            for lib in &self.tools {
                ui.selectable_value(t, lib.on(wood), &lib.name).on_hover_text(lib.summary());
            }
        });
        let known = self.tools.iter().position(|x| x.name == t.name);
        let stored = known.map(|i| self.tools[i].on(wood));
        let same = stored.as_ref() == Some(&*t);
        ui.horizontal(|ui| {
            hint(ui, t.summary());
            if known.is_some() && ui.button(tr("Edit in library")).clicked() {
                self.tool = known.unwrap();
                self.library = true;
                self.setting = None;
                self.values_for = self.tools[self.tool].own.contains_key(wood).then(|| wood.clone());
            }
        });
        ui.collapsing(tr("Cutting values for this toolpath"), |ui| grid(ui, "cutting", |ui| cutting_values(ui, t)));
        if let (OpKind::Finish { .. }, Some(r)) = (&op.kind, t.ridges()) {
            hint(ui, say!("Leaves ridges of about {} mm. A wider stepover is quicker but rougher.", format!("{r:.3}")));
        }
        if !same {
            hint(ui, if known.is_some() { tr("These values differ from the tool library.") } else { tr("This tool is not in the library.") });
            ui.horizontal_wrapped(|ui| match (known, stored) {
                (Some(i), Some(stored)) => {
                    let differs = t.cutting() != stored.cutting();
                    if ui.button(tr("Use library values")).clicked() {
                        *t = stored;
                    }
                    if differs && ui.button(say!("Save for {}", wood)).clicked() {
                        self.tools[i].own.insert(wood.clone(), t.cutting());
                    }
                }
                _ => {
                    if ui.button(tr("Save to library")).clicked() {
                        self.tools.push(t.clone());
                    }
                }
            });
        }

        ui.add_space(8.0);
        match info {
            Some(Ok(j)) => {
                ui.label(say!("About {}, {} mm deep", time(j.minutes), two(-j.deepest)));
            }
            Some(Err(e)) => {
                ui.label(RichText::new(e).color(BAD));
            }
            None => hint(ui, tr("Calculating…")),
        }
        ui.horizontal(|ui| {
            let ops = &mut self.project.ops;
            let same = |i: &usize| ops[*i].face == ops[k].face;
            let (up, down) = ((0..k).rev().find(same), (k + 1..ops.len()).find(same));
            if ui.add_enabled(up.is_some(), egui::Button::new(tr("Earlier"))).clicked() {
                ops.swap(k, up.unwrap());
                self.pick = Pick::Op(up.unwrap());
            }
            if ui.add_enabled(down.is_some(), egui::Button::new(tr("Later"))).clicked() {
                ops.swap(k, down.unwrap());
                self.pick = Pick::Op(down.unwrap());
            }
            if ui.button(tr("Remove")).clicked() {
                ops.remove(k);
                self.pick = Pick::None;
            }
        });
    }

    fn warnings(&self, ui: &mut Ui) {
        let Some(s) = self.current() else { return };
        if !s.warnings.is_empty() {
            title(ui, tr("Please check"));
            for w in &s.warnings {
                ui.label(w);
            }
        }
    }

    // ---- 4 Simulate

    /// Why the job cannot be simulated right now, if so.
    fn cannot_play(&self) -> Option<&'static str> {
        let Some(s) = self.current() else { return Some(tr("Calculating…")) };
        if s.jobs.is_empty() {
            return Some(tr("No toolpaths yet. Add them in Toolpaths."));
        }
        s.jobs.iter().any(|j| j.is_err()).then_some(tr("Fix the toolpath marked in red in Toolpaths first."))
    }

    fn start(&mut self) {
        let Some(s) = self.current() else { return };
        let jobs = self.order().into_iter().filter_map(|k| {
            let o = &self.project.ops[k];
            let job = s.jobs[k].as_ref().ok()?.clone();
            // Edited G-code is played as it will be cut.
            let edited = o.edits.as_ref().and_then(|_| Listing::new(&self.project, o, &job.path, "").ok()).filter(|l| !l.stale);
            let job = edited.map_or(job.clone(), |l| Arc::new(Job { minutes: crate::sim::minutes(&l.path, &o.tool), path: l.path, ..*job }));
            Some((k, o.name.clone(), o.face, o.tool.clone(), job))
        }).collect();
        // One node per screen vertex is enough here and keeps playback quick.
        let mut p = Player::new(self.project.blank(view_step(&self.project.stock), 0.0), jobs);
        p.speed = self.speed;
        p.playing = true;
        self.player = Some(p);
        self.played = Some((self.project.clone(), self.mesh_id));
        self.drawn = None;
    }

    fn stop(&mut self) {
        self.player = None;
        self.cutting = None;
        self.played = None;
        self.drawn = None;
        if let Some(v) = &mut self.view {
            v.clear_tool();
        }
    }

    fn simulation(&mut self, ui: &mut Ui) {
        if let Some(why) = self.cannot_play() {
            title(ui, tr("Simulate"));
            for (op, j) in self.project.ops.iter().enumerate().filter_map(|(k, o)| Some((o, self.current()?.jobs.get(k)?.as_ref().err()?))) {
                ui.label(RichText::new(format!("{}: {j}", op.name)).color(BAD));
            }
            hint(ui, why);
            return;
        }
        if let Some(p) = &mut self.player {
            let now = p.now().step;
            let mut side = None;
            for k in 0..p.steps.len() {
                let s = &p.steps[k];
                if side != Some(s.face) {
                    side = Some(s.face);
                    title(ui, side_name(s.face));
                }
                let (d, at) = (format!("{} · {}", s.tool.name, time(s.job.minutes)), s.start);
                if Self::row(ui, k == now, &s.name, &d, SOFT) {
                    p.seek(at);
                }
            }
            hint(ui, say!("Together about {}, without tool changes", time(p.total / 60.0)));
        }
        if let Some(s) = self.current() {
            if let Some((g, l)) = s.check {
                title(ui, tr("Compared with the STL"));
                let (text, c) = if g > 0.05 { (say!("Cuts {} mm too deep", two(g)), BAD) } else { (tr("No gouges").to_string(), GOOD) };
                ui.label(RichText::new(text).color(c));
                hint(ui, say!("Up to {} mm left where the tool cannot reach", two(l)));
            }
        }
        if self.project.ops.iter().any(|o| o.edits.is_some()) {
            title(ui, tr("Edited G-code"));
            hint(ui, tr("The simulation plays the lines you edited, but at the feeds of the tool. The comparison and the warnings here are for the calculated toolpaths."));
        }
        self.warnings(ui);
        ui.add_space(8.0);
        hint(ui, tr("Shows the cutter only, not the holder or clamps."));
    }

    fn transport(&mut self, ui: &mut Ui) {
        let Some(p) = &mut self.player else { return };
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), egui::Sense::click_and_drag());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, tr("Timeline")));
        if let Some(q) = r.interact_pointer_pos() {
            p.seek(((q.x - rect.left()) / rect.width()).clamp(0.0, 1.0) as f64 * p.total);
        }
        let x = |t: f64| rect.left() + (t / p.total.max(1e-9)) as f32 * rect.width();
        let paint = ui.painter().with_clip_rect(rect);
        for (k, s) in p.steps.iter().enumerate() {
            let b = egui::Rect::from_min_max(egui::pos2(x(s.start) + 1.0, rect.top()), egui::pos2(x(s.end) - 1.0, rect.bottom()));
            paint.rect_filled(b, 4.0, if k % 2 == 0 { RAISED } else { Color32::from_rgb(64, 72, 75) });
            let done = egui::Rect::from_min_max(b.min, egui::pos2(x(p.time()).min(b.right()), b.bottom()));
            if done.width() > 0.0 {
                paint.rect_filled(done, 4.0, Color32::from_rgb(120, 82, 38));
            }
            let text = paint.layout_no_wrap(s.name.clone(), egui::FontId::proportional(12.0), INK);
            if text.size().x + 12.0 < b.width() {
                paint.galley(egui::pos2(b.left() + 7.0, b.center().y - text.size().y / 2.0), text, INK);
            }
        }
        paint.line_segment([egui::pos2(x(p.time()), rect.top()), egui::pos2(x(p.time()), rect.bottom())], egui::Stroke::new(3.0, ACCENT));
        ui.horizontal(|ui| {
            let b = egui::Button::new(RichText::new(if p.playing { tr("Pause") } else { tr("Play") }).strong().color(Color32::from_rgb(30, 24, 16))).fill(ACCENT);
            if ui.add_sized([70.0, 28.0], b).on_hover_text(tr("Space bar")).clicked() {
                p.toggle();
            }
            if ui.button(tr("Previous")).on_hover_text(tr("Start of this operation, then the one before")).clicked() {
                p.seek(p.previous());
            }
            if ui.button(tr("Next")).on_hover_text(tr("End of this operation")).clicked() {
                p.seek(p.next());
            }
            ui.separator();
            for v in [1.0, 10.0, 60.0, 300.0] {
                if ui.selectable_label(p.speed == v, format!("{v}×")).clicked() {
                    p.speed = v;
                    self.speed = v;
                }
            }
            ui.separator();
            ui.checkbox(&mut self.trail, tr("Path so far"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(say!("{} of {}, {} left", clock(p.time()), clock(p.total), clock(p.total - p.time()))).color(SOFT));
            });
        });
        let now = p.now();
        let s = &p.steps[now.step];
        let zero = self.project.zero_at(s.face);
        let at: crate::P3 = std::array::from_fn(|k| now.at[k] - zero[k]);
        let what = match now.kind {
            _ if p.time() >= p.total => tr("finished").to_string(),
            Kind::Rapid => tr("fast move").to_string(),
            Kind::Plunge => say!("plunging at {} mm/min", s.tool.plunge.round()),
            Kind::Cut => say!("cutting at {} mm/min", s.tool.feed.round()),
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("X {:.2}   Y {:.2}   Z {:.2}", at[0] + 0.0, at[1] + 0.0, at[2] + 0.0)).monospace());
            ui.label(format!("{} · {}", s.name, s.tool.name));
            ui.label(RichText::new(what).color(SOFT));
        });
    }

    // ---- 5 Export

    fn output(&mut self, ui: &mut Ui) {
        title(ui, tr("Controller"));
        egui::ComboBox::from_id_salt("post").selected_text(&self.project.post.name).width(270.0).show_ui(ui, |ui| {
            for p in gcode::posts() {
                ui.selectable_value(&mut self.project.post, p.clone(), &p.name);
            }
        });
        title(ui, tr("Files, in working order"));
        if self.project.ops.is_empty() {
            hint(ui, tr("No toolpaths yet. Add them in Toolpaths."));
        }
        let mut side = None;
        for (n, k) in self.order().into_iter().enumerate() {
            let face = self.project.ops[k].face;
            if side != Some(face) {
                side = Some(face);
                ui.label(say!("{}: zero {}", side_name(face), self.project.zero[face as usize].label()));
            }
            let mut on = !self.skip.contains(&k);
            if let Some((_, typed)) = self.renaming.as_mut().filter(|r| r.0 == k) {
                let r = ui.add(egui::TextEdit::singleline(typed).hint_text(tr("Empty: automatic name")).desired_width(f32::INFINITY));
                if r.lost_focus() {
                    let typed = typed.clone();
                    self.renaming = None;
                    if !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        self.rename_file(k, &typed);
                    }
                } else if !r.has_focus() {
                    r.request_focus();
                }
            } else if ui.checkbox(&mut on, self.file_name(n, k)).changed() {
                if on { self.skip.remove(&k) } else { self.skip.insert(k) };
            }
            let (d, c) = match self.current().and_then(|s| s.jobs.get(k)) {
                Some(Ok(j)) => (format!("{} · {}", self.project.ops[k].tool.name, time(j.minutes)), SOFT),
                Some(Err(e)) => (e.clone(), BAD),
                None => (tr("calculating").into(), SOFT),
            };
            ui.scope(|ui| {
                ui.spacing_mut().interact_size.y = 14.0;
                ui.horizontal(|ui| {
                    ui.add_space(-ui.spacing().item_spacing.x + 26.0);
                    ui.label(RichText::new(d).small().color(c));
                    if self.project.ops[k].edits.is_some() {
                        ui.label(RichText::new(tr("edited")).small().color(ACCENT));
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.add_space(-ui.spacing().item_spacing.x + 26.0);
                if ui.button(tr("Rename")).clicked() {
                    self.renaming = Some((k, self.file_name(n, k)));
                }
                let open = self.viewer.as_ref().is_some_and(|v| v.op == k);
                let ready = self.current().is_some_and(|s| s.jobs.get(k).is_some_and(|j| j.is_ok()));
                if ui.add_enabled(ready, egui::Button::selectable(open, tr("View G-code"))).clicked() {
                    if open { self.close_viewer() } else { self.view_gcode(k) }
                }
            });
            ui.add_space(4.0);
        }
        self.warnings(ui);
        ui.add_space(12.0);
        let ready = self.current().is_some_and(|s| {
            let chosen: Vec<_> = (0..s.jobs.len()).filter(|k| !self.skip.contains(k)).collect();
            !chosen.is_empty() && chosen.iter().all(|k| s.jobs[*k].is_ok())
        });
        let b = egui::Button::new(RichText::new(tr("Export toolpaths…")).strong().color(DARK)).fill(ACCENT);
        if ui.add_enabled_ui(ready, |ui| ui.add_sized([ui.available_width(), 38.0], b)).inner.clicked() {
            self.export();
        }
    }

    // ---- Tool library

    fn tool_library(&mut self, ctx: &egui::Context) {
        let mut open = self.library;
        egui::Window::new(tr("Tool library")).open(&mut open).collapsible(false).resizable(false).fixed_size([620.0, 560.0]).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
            ui.set_min_height(540.0);
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(270.0);
                    ui.horizontal(|ui| {
                        let mut new = None;
                        if ui.button(tr("+ New tool")).clicked() {
                            new = Some(Tool { name: tr("New tool").into(), ..default_tools().remove(0) });
                        }
                        if let Some(t) = self.tools.get(self.tool) {
                            if ui.button(tr("Duplicate")).clicked() {
                                new = Some(t.clone());
                            }
                            if ui.button(tr("Delete")).clicked() {
                                self.ask = Some(Ask::DeleteTool(self.tool));
                            }
                        }
                        if let Some(mut t) = new {
                            t.name = free_name(&t.name, |n| self.tools.iter().any(|x| x.name == n));
                            self.tools.push(t);
                            self.tool = self.tools.len() - 1;
                        }
                    });
                    egui::ScrollArea::vertical().id_salt("toolrows").max_height(490.0).show(ui, |ui| {
                        for k in 0..self.tools.len() {
                            let t = &self.tools[k];
                            let wrong = t.validate().and_then(|_| t.own.keys().try_for_each(|m| t.on(m).validate()));
                            let (d, c) = wrong.err().map_or((t.summary(), SOFT), |e| (e, BAD));
                            if Self::row(ui, self.tool == k, &t.name, &d, c) {
                                self.tool = k;
                            }
                        }
                    });
                });
                ui.separator();
                ui.vertical(|ui| {
                    let twice = self.tools.get(self.tool).is_some_and(|t| self.tools.iter().filter(|x| x.name == t.name).count() > 1);
                    let Some(t) = self.tools.get_mut(self.tool) else {
                        hint(ui, tr("Choose a tool to see its values."));
                        return;
                    };
                    ui.add(egui::TextEdit::singleline(&mut t.name).desired_width(270.0));
                    if twice {
                        ui.label(RichText::new(tr("Another tool has this name")).color(BAD));
                    }
                    shape_picker(ui, t);
                    grid(ui, "libtool", |ui| {
                        num(ui, tr("Diameter"), &mut t.diameter, 0.05..=100.0, "mm");
                        match &mut t.shape {
                            Shape::V { angle } => num(ui, tr("V angle"), angle, 5.0..=170.0, "°"),
                            Shape::TaperedBall { tip_radius, half_angle } => {
                                num(ui, tr("Tip radius"), tip_radius, 0.02..=20.0, "mm");
                                num(ui, tr("Angle per side"), half_angle, 0.5..=45.0, "°");
                            }
                            _ => {}
                        }
                        hint(ui, tr("Tool number"));
                        ui.add_sized([110.0, 26.0], egui::DragValue::new(&mut t.number).range(1..=999));
                        ui.end_row();
                    });
                    title(ui, tr("Cutting values"));
                    let values = &mut self.values_for;
                    let label = |t: &Tool, m: &str| if t.own.contains_key(m) { say!("{}, own values", m) } else { m.to_string() };
                    let shown = values.as_deref().map_or(tr("Standard, for all materials").to_string(), |m| label(t, m));
                    egui::ComboBox::from_id_salt("valuesfor").selected_text(shown).width(270.0).height(420.0).truncate().show_ui(ui, |ui| {
                        ui.selectable_value(values, None, tr("Standard, for all materials"));
                        // Also materials that are no longer in the list but still have values here.
                        let list = self.settings.materials.iter().map(|m| &m.name);
                        let gone = t.own.keys().filter(|k| !self.settings.materials.iter().any(|m| m.name == **k));
                        for m in list.chain(gone) {
                            ui.selectable_value(values, Some(m.clone()), label(t, m));
                        }
                    });
                    match values {
                        None => grid(ui, "libvalues", |ui| cutting_values(ui, t)),
                        Some(m) => {
                            let mut own = t.own.contains_key(m);
                            if ui.checkbox(&mut own, tr("Own values for this material")).changed() {
                                if own { t.own.insert(m.clone(), t.cutting()); } else { t.own.remove(m); }
                            }
                            let mut v = t.on(m);
                            ui.add_enabled_ui(own, |ui| grid(ui, "libvalues", |ui| cutting_values(ui, &mut v)));
                            if own {
                                t.own.insert(m.clone(), v.cutting());
                            }
                        }
                    }
                    hint(ui, tr("Saved automatically. Existing toolpaths keep the values they were made with."));
                });
            });
        });
        self.library = open;
        // Store once the mouse is released, not on every step of a drag.
        if self.tools != self.stored && !ctx.input(|i| i.pointer.any_down()) {
            self.stored = self.tools.clone();
            if let Err(e) = settings::write(self.tools_path.as_deref(), &self.tools) {
                self.note = Some((say!("Could not save the tool library: {}", e), true));
            }
        }
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        if let Some(tab) = self.setting {
            let mut open = true;
            egui::Window::new(tr("Settings")).id(egui::Id::unique("settings")).open(&mut open).collapsible(false).resizable(false).fixed_size([620.0, 470.0]).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
                ui.set_min_size(vec2(600.0, 450.0));
                ui.horizontal(|ui| {
                    for (t, name) in [(Tab::General, tr("General")), (Tab::Materials, tr("Materials")), (Tab::Machine, tr("Machine"))] {
                        if ui.add_sized([110.0, 30.0], egui::Button::selectable(t == tab, name)).clicked() {
                            self.setting = Some(t);
                        }
                    }
                });
                ui.separator();
                match tab {
                    Tab::General => self.general(ui),
                    Tab::Materials => self.materials(ui),
                    Tab::Machine => {
                        title(ui, tr("Your machine"));
                        grid(ui, "machine", |ui| {
                            num(ui, tr("Rapid speed"), &mut self.settings.machine.rapid, 100.0..=100000.0, "mm/min");
                            num(ui, tr("Acceleration"), &mut self.settings.machine.accel, 10.0..=20000.0, "mm/s²");
                        });
                        hint(ui, tr("Only for time estimates and the simulation. The G-code stays the same."));
                        if ui.add_enabled(self.settings.machine != Machine::default(), egui::Button::new(tr("Standard values"))).clicked() {
                            self.settings.machine = Machine::default();
                        }
                    }
                }
            });
            if !open {
                self.setting = None;
            }
        }
        // Store once the mouse is released, not on every step of a drag.
        if self.settings != self.settled && !ctx.input(|i| i.pointer.any_down()) {
            if self.settings.machine != self.settled.machine {
                self.settings.machine.set();
                self.mesh_id += 1; // times change, so calculate again
            }
            self.settled = self.settings.clone();
            if let Err(e) = settings::write(self.tools_path.as_deref().map(settings_file).as_deref(), &self.settings) {
                self.note = Some((say!("Could not save the settings: {}", e), true));
            }
        }
    }

    fn general(&mut self, ui: &mut Ui) {
        title(ui, tr("Language"));
        ui.horizontal(|ui| {
            for l in Language::ALL {
                if ui.selectable_label(l == Language::now(), l.label()).clicked() {
                    self.set_language(l);
                }
            }
        });
        title(ui, tr("New projects start with"));
        let p = self.settings.new_project(None);
        let s = &p.stock;
        ui.label(say!("Block {} x {} x {} mm {}", s.width, s.height, s.thickness, s.material.name));
        for face in [Face::Front, Face::Back] {
            ui.label(say!("{}: zero {}", side_name(face), p.zero[face as usize].label()));
        }
        ui.label(format!("{}: {}", tr("Controller"), p.post.name));
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let now = Start::of(&self.project);
            if ui.add_enabled(now != Start::of(&p), egui::Button::new(tr("Use the setup of this project"))).clicked() {
                self.settings.start = Some(now);
            }
            if ui.add_enabled(self.settings.start.is_some(), egui::Button::new(tr("Standard values"))).clicked() {
                self.settings.start = None;
            }
        });
    }

    fn materials(&mut self, ui: &mut Ui) {
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(270.0);
                ui.horizontal(|ui| {
                    let list = &self.settings.materials;
                    let mut new = None;
                    if ui.button(tr("+ New material")).clicked() {
                        new = Some(Material { name: tr("New material").into(), color: [200, 170, 130], grain: 0.0 });
                    }
                    let mut twin = None;
                    if let Some(m) = list.get(self.material) {
                        if ui.button(tr("Duplicate")).clicked() {
                            new = Some(m.clone());
                            twin = Some(m.name.clone());
                        }
                        if ui.add_enabled(list.len() > 1, egui::Button::new(tr("Delete"))).clicked() {
                            self.ask = Some(Ask::DeleteMaterial(self.material));
                        }
                    }
                    if let Some(mut m) = new {
                        m.name = free_name(&m.name, |n| list.iter().any(|x| x.name == n));
                        // A copy starts with the same cutting values.
                        for t in &mut self.tools {
                            if let Some(c) = twin.as_ref().and_then(|n| t.own.get(n)).copied() {
                                t.own.insert(m.name.clone(), c);
                            }
                        }
                        self.settings.materials.push(m);
                        self.material = self.settings.materials.len() - 1;
                        self.naming = None;
                    }
                });
                egui::ScrollArea::vertical().id_salt("materialrows").max_height(350.0).show(ui, |ui| {
                    for (k, m) in self.settings.materials.iter().enumerate() {
                        let at = ui.cursor().min + vec2(ui.available_width() - 36.0, 10.0);
                        let detail = if m.grain > 0.0 { say!("Wood grain {} %", m.grain.round()) } else { tr("No wood grain").into() };
                        if Self::row(ui, self.material == k, &m.name, &detail, SOFT) {
                            self.material = k;
                            self.naming = None;
                        }
                        let [r, g, b] = m.color;
                        ui.painter().rect_filled(egui::Rect::from_min_size(at, vec2(22.0, 22.0)), 4.0, Color32::from_rgb(r, g, b));
                    }
                });
            });
            ui.separator();
            ui.vertical(|ui| {
                let Some(old) = self.settings.materials.get(self.material) else { return };
                let mut m = old.clone();
                // Cutting values are found by name, so a name only counts once it is free.
                let mut name = self.naming.take().unwrap_or(m.name.clone());
                ui.add(egui::TextEdit::singleline(&mut name).desired_width(270.0));
                let twice = self.settings.materials.iter().enumerate().any(|(k, x)| k != self.material && x.name == name);
                if twice || name.is_empty() {
                    self.naming = Some(name);
                } else {
                    m.name = name;
                }
                if twice {
                    ui.label(RichText::new(tr("Another material has this name")).color(BAD));
                }
                grid(ui, "material", |ui| {
                    hint(ui, tr("Colour"));
                    ui.spacing_mut().interact_size.x = 110.0;
                    ui.color_edit_button_srgb(&mut m.color);
                    ui.end_row();
                    num(ui, tr("Wood grain"), &mut m.grain, 0.0..=100.0, "%");
                });
                if m != self.settings.materials[self.material] {
                    self.change_material(self.material, m.clone());
                }
                title(ui, tr("Cutting values"));
                hint(ui, tr("Click a tool to give it its own values for this material."));
                egui::ScrollArea::vertical().id_salt("materialtools").max_height(210.0).show(ui, |ui| {
                    for (k, t) in self.tools.iter().enumerate() {
                        let own = t.own.get(&m.name).map(|c| format!("{} mm/min, {} {}", c.feed, c.rpm, tr("rpm")));
                        let (d, c) = own.map_or((tr("Standard values").into(), SOFT), |d| (d, ACCENT));
                        if Self::row(ui, false, &t.name, &d, c) {
                            self.tool = k;
                            self.values_for = Some(m.name.clone());
                            self.library = true;
                            self.setting = None;
                        }
                    }
                });
            });
        });
    }

    // ---- 3D view

    /// Puts the right content for this step on the graphics card.
    fn load_view(&mut self, rs: &eframe::egui_wgpu::RenderState) {
        let (Some(view), Some(s)) = (&mut self.view, &self.scene) else { return };
        let (p, stock) = (&s.project, &s.project.stock);
        let designing = matches!(self.step, Step::Setup | Step::Design);
        match s.placed.as_ref().zip(s.shape.as_ref()) {
            Some((m, shape)) if designing => view.set_model(rs, m, shape, p.thickness_at(Face::Front), stock, p.flip),
            _ if designing => {
                let whole = p.blank(stock.width.max(stock.height).max(0.1), 0.0);
                view.set_carved(rs, [&whole, &whole], [true; 2], stock, p.flip);
            }
            _ => view.set_carved(rs, [&s.stock[0], &s.stock[1]], [true; 2], stock, p.flip),
        }
        if designing {
            let lines: Vec<_> = p.art.iter().enumerate().filter_map(|(k, a)| Some((a.regions().ok()?, self.pick == Pick::Art(k), a.face == Face::Back))).collect();
            view.set_outlines(rs, p, &lines);
        } else {
            if let Some((v, Some(Ok(l)))) = self.viewer.as_ref().map(|v| (v, &v.listing)) {
                let back = p.ops[v.op].face == Face::Back;
                view.set_path(rs, Some(&l.path), |q| if back { p.turned(q) } else { q });
                return;
            }
            let job = if let (Pick::Op(k), true, Step::Toolpaths) = (self.pick, self.paths, self.step) { s.jobs.get(k).and_then(|j| Some((j.as_ref().ok()?, p.ops[k].face))) } else { None };
            view.set_path(rs, job.map(|j| &j.0.path), |q| if job.is_some_and(|j| j.1 == Face::Back) { p.turned(q) } else { q });
        }
    }

    fn viewport(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        // A simulation of an outdated job would mislead, so it starts again.
        if self.player.is_some() && self.played.as_ref().is_none_or(|(p, m)| *p != self.project || *m != self.mesh_id) {
            self.stop();
        }
        if self.step == Step::Simulate && self.player.is_none() && self.cannot_play().is_none() {
            self.start();
        }
        if let Some(p) = &mut self.player {
            let free = ui.ctx().memory(|m| m.focused().is_none());
            if free && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Space)) {
                p.toggle();
            }
            p.tick(ui.input(|i| i.stable_dt).min(0.1) as f64);
            if p.playing {
                ui.ctx().request_repaint();
            }
        }
        // Follow the job when it moves on to the other side of the block.
        if let Some(p) = &self.player {
            let face = p.steps[p.now().step].face;
            if self.cutting != Some(face) {
                self.cutting = Some(face);
                self.turn_to(face);
            }
        }
        if self.cam.settle(ui.input(|i| i.stable_dt).min(0.05)) {
            ui.ctx().request_repaint();
        }
        ui.horizontal(|ui| {
            ui.set_min_height(26.0);
            ui.label(RichText::new(side_name(self.face)).size(16.0).strong());
            if self.step == Step::Toolpaths && matches!(self.pick, Pick::Op(_)) {
                ui.separator();
                ui.checkbox(&mut self.paths, tr("Show lines"));
                if self.paths {
                    ui.spacing_mut().slider_width = 220.0;
                    ui.add(egui::Slider::new(&mut self.shown, 0.0..=1.0).show_value(false));
                }
            }
            if !self.cam.upright() {
                ui.separator();
                hint(ui, tr("Double-click straightens the view"));
            } else if !self.turned {
                ui.separator();
                hint(ui, tr("Drag the block right over to work on the other side"));
            }
        });
        let Some(rs) = frame.wgpu_render_state() else {
            ui.label(tr("No graphics device found"));
            return;
        };
        let below = if self.player.is_some() { 104.0 } else { 0.0 };
        let (rect, r) = ui.allocate_exact_size((ui.available_size() - vec2(0.0, below)).max(vec2(10.0, 10.0)), egui::Sense::click_and_drag());
        self.transport(ui);
        let d = r.drag_delta();
        if r.dragged_by(egui::PointerButton::Primary) && !ui.input(|i| i.modifiers.shift) {
            if self.cam.drag(&self.project, d.x, d.y) {
                self.face = if self.face == Face::Front { Face::Back } else { Face::Front };
                self.turned = true;
                ui.ctx().request_repaint();
            }
        } else if r.dragged() {
            self.cam.pan(d.x / rect.height() * 0.62, d.y / rect.height() * 0.62);
        }
        if !r.dragged() {
            self.cam.release();
        }
        if r.double_clicked() {
            self.cam.straighten();
            ui.ctx().request_repaint();
        }
        if r.hovered() {
            let z = ui.input(|i| i.smooth_scroll_delta.y * 0.003 + i.zoom_delta().ln());
            self.cam.dist = (self.cam.dist * (-z).exp()).clamp(5.0, 20000.0);
        }
        self.view.get_or_insert_with(|| View::new(rs));
        let want = (self.step, self.pick, self.paths);
        let mut shown = if self.step == Step::Toolpaths { self.shown } else { 1.0 };
        let mark = self.viewer.as_ref().and_then(|v| Some((v.op, v.mark()?)));
        if let Some((_, (share, _))) = mark {
            shown = share;
        }
        if let Some(p) = &self.player {
            let view = self.view.as_mut().unwrap();
            let now = p.now();
            let s = &p.steps[now.step];
            let place = |q| if s.face == Face::Back { self.project.turned(q) } else { q };
            if self.framed != Some(p.time()) || self.drawn.is_none() {
                let [front, back] = p.stock();
                // During playback only the side being cut changes.
                let all = !p.playing || self.framed.is_none() || self.drawn.is_none() || s.start + p.speed > p.time();
                let new = [all || s.face == Face::Front, all || s.face == Face::Back];
                view.set_carved(rs, [front, back], new, &self.project.stock, self.project.flip);
                view.set_tool(rs, Some((&s.tool, now.at)), place);
                self.framed = Some(p.time());
            }
            let trail = self.trail.then_some(now.step);
            if self.trailed != Some(trail) || self.drawn.is_none() {
                view.set_path(rs, trail.map(|_| &s.job.path), place);
                self.trailed = Some(trail);
            }
            self.drawn = Some(want);
            shown = now.moves as f32 / s.job.path.moves.len().max(1) as f32;
        } else if self.drawn != Some(want) && self.scene.is_some() {
            self.load_view(rs);
            self.drawn = Some(want);
        }
        let px = ui.ctx().pixels_per_point();
        let size = [(rect.width() * px) as u32, (rect.height() * px) as u32];
        let id = self.view.as_mut().unwrap().draw(rs, size, &self.cam, (self.face == Face::Back).then_some(&self.project), BG, shown);
        let origin = self.project.zero_at(self.face).map(|v| v as f32);
        let reach = self.project.stock.width.min(self.project.stock.height) as f32 * 0.22;
        ui.painter().image(id, rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        // Zero marker, always drawn on top so it is never hidden inside the block.
        let to = |p: [f32; 3]| self.cam.project(p, rect.width() / rect.height()).map(|q| rect.min + vec2(q[0] * rect.width(), q[1] * rect.height()));
        let paint = ui.painter().with_clip_rect(rect.with_min_y(ui.max_rect().top()));
        if let Some(o) = to(origin) {
            for (k, (name, c)) in [("X", Color32::from_rgb(236, 92, 80)), ("Y", Color32::from_rgb(110, 200, 110)), ("Z", Color32::from_rgb(105, 165, 245))].into_iter().enumerate() {
                let mut e = origin;
                e[k] += reach;
                if let Some(e) = to(e).filter(|e| (*e - o).length() > 8.0) {
                    paint.line_segment([o, e], egui::Stroke::new(5.0, Color32::from_black_alpha(140)));
                    paint.arrow(o, e - o, egui::Stroke::new(2.5, c));
                    paint.text(e + (e - o).normalized() * 11.0, egui::Align2::CENTER_CENTER, name, egui::FontId::proportional(14.0), c);
                }
            }
            paint.circle(o, 5.0, INK, egui::Stroke::new(2.0, Color32::BLACK));
        }
        // Where the tool is after the selected line of G-code.
        if let Some((_, (_, at))) = mark.filter(|m| self.project.ops[m.0].face == self.face) {
            if let Some(q) = to(at.map(|v| v as f32)) {
                paint.circle(q, 6.0, ACCENT, egui::Stroke::new(2.0, Color32::BLACK));
            }
        }
    }

    fn dialog(&mut self, ctx: &egui::Context) {
        let Some(ask) = &self.ask else { return };
        let (text, yes) = match ask {
            Ask::Overwrite(dir, f) => (say!("{} already has {} of these files. Replace them?", dir.display(), f.iter().filter(|f| f.0.exists()).count()), tr("Replace")),
            Ask::Edited(what, _) => (say!("These files contain G-code edited by hand:\n\n{}\n\nTest them in the air first.", what), tr("Export anyway")),
            Ask::Edit => (tr("Editing G-code by hand can break the tool, the workpiece or the machine. justCNC compares your lines with the calculated toolpath, but it cannot find every mistake, and it does not check spindle, tool or other machine commands.\n\nEdit last: when the toolpath, zero point or cutting values change afterwards, the edits no longer fit and have to be made again.").into(), tr("Edit anyway")),
            Ask::DropEdits(_) => (tr("Discard all lines edited by hand and go back to the calculated G-code?").into(), tr("Discard edits")),
            Ask::DeleteTool(k) => (say!("Delete \"{}\" from the library? Toolpaths that use it keep working.", self.tools.get(*k).map_or("", |t| &t.name)), tr("Delete tool")),
            Ask::DeleteMaterial(k) => (say!("Delete \"{}\" and its cutting values? Projects that use it keep both.", self.settings.materials.get(*k).map_or("", |m| &m.name)), tr("Delete material")),
            Ask::New | Ask::Open => (tr("Your changes are not saved. Continue without saving?").into(), tr("Discard changes")),
        };
        let mut answer = None;
        egui::Modal::new(egui::Id::unique("ask")).show(ctx, |ui| {
            ui.set_width(340.0);
            ui.label(text);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(tr("Cancel")).clicked() {
                    answer = Some(false);
                }
                if ui.button(yes).clicked() {
                    answer = Some(true);
                }
            });
        });
        if let Some(a) = answer {
            let ask = self.ask.take();
            if a {
                match ask {
                    Some(Ask::Overwrite(dir, f)) => self.write_files(&dir, &f),
                    Some(Ask::Edited(_, f)) => self.choose_folder(f),
                    Some(Ask::Edit) => _ = self.viewer.as_mut().map(|v| v.editing = true),
                    Some(Ask::DropEdits(k)) if k < self.project.ops.len() => self.project.ops[k].edits = None,
                    Some(Ask::DeleteTool(k)) if k < self.tools.len() => {
                        self.tools.remove(k);
                        self.tool = k.saturating_sub(1);
                    }
                    Some(Ask::DeleteMaterial(k)) if k < self.settings.materials.len() && self.settings.materials.len() > 1 => {
                        let m = self.settings.materials.remove(k);
                        self.tools.iter_mut().for_each(|t| _ = t.own.remove(&m.name));
                        self.naming = None;
                        self.material = k.saturating_sub(1);
                    }
                    Some(Ask::New) => self.new_project(),
                    Some(Ask::Open) => self.open_dialog(),
                    _ => {}
                }
            }
        }
    }
}

/// A file name every system and controller can handle, without the extension.
fn clean_name(s: &str, extension: &str) -> String {
    let s = s.trim();
    let end = s.len().saturating_sub(extension.len() + 1);
    let s = if s.is_char_boundary(end) && s[end..].eq_ignore_ascii_case(&format!(".{extension}")) { &s[..end] } else { s };
    let c: String = gcode::plain(s).chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).take(80).collect();
    c.trim_matches(['.', '_']).to_string()
}

/// Kept next to the tool library.
fn settings_file(tools: &Path) -> PathBuf {
    tools.with_file_name("settings.json")
}

fn tools_file() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    Some(if cfg!(target_os = "macos") { home.join("Library/Application Support/justCNC/tools.json") } else { home.join(".config/justCNC/tools.json") })
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        for p in dropped {
            match p.extension().map(|e| e.to_string_lossy().to_lowercase()).as_deref() {
                Some("stl") => self.load_model(&p),
                Some("svg") => self.load_svg(&p),
                _ => self.note = Some((tr("Only STL and SVG files can be dropped here").into(), true)),
            }
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S)) {
            self.save();
        }
        self.sync(&ctx);
        self.refresh_viewer();
        let pad = |m| egui::Frame::new().fill(PANEL).inner_margin(m);
        egui::Panel::top("top").exact_size(52.0).frame(pad(egui::Margin::symmetric(12, 6))).show(ui, |ui| self.top(ui));
        egui::Panel::left("panel").exact_size(322.0).resizable(false).frame(pad(egui::Margin::same(12))).show(ui, |ui| self.panel(ui));
        if self.viewer.is_some() {
            egui::Panel::right("gcode").exact_size(560.0).resizable(false).frame(pad(egui::Margin::same(12))).show(ui, |ui| self.gcode_panel(ui));
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG).inner_margin(8)).show(ui, |ui| self.viewport(ui, frame));
        self.tool_library(&ctx);
        self.settings_window(&ctx);
        self.dialog(&ctx);
    }
}
