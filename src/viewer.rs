//! G-code beside the block: sort, filter, step through and, after a warning, edit.
use super::*;
use crate::gcode::Edits;

#[derive(Clone, Copy, PartialEq)]
enum Column {
    File,
    Axis(usize),
}

pub struct Viewer {
    pub op: usize,
    /// What the listing was made from.
    built: Option<(Project, Language)>,
    pub listing: Option<Result<Listing, String>>,
    /// Visible lines, in the order shown.
    order: Vec<usize>,
    sort: (Column, bool),
    limits: [(bool, f64, f64); 3],
    only_changed: bool,
    arranged: bool,
    selected: Option<usize>,
    follow: bool,
    pub editing: bool,
    /// Line of the calculated file, its text now, and what is being typed.
    draft: Option<(usize, String, String)>,
    error: Option<String>,
}

const AXES: [&str; 3] = ["X", "Y", "Z"];
const ROW: f32 = 21.0;

impl Viewer {
    pub fn new(op: usize) -> Viewer {
        Viewer { op, built: None, listing: None, order: vec![], sort: (Column::File, false), limits: [(false, 0.0, 0.0); 3], only_changed: false, arranged: false, selected: None, follow: false, editing: false, draft: None, error: None }
    }

    fn list(&self) -> Option<&Listing> {
        self.listing.as_ref()?.as_ref().ok()
    }

    /// Share of the moves up to the selected line, and where the tool is then.
    pub fn mark(&self) -> Option<(f32, crate::P3)> {
        let l = self.list()?;
        let k = self.selected?;
        let done = l.lines.get(k)?.moves;
        Some((done as f32 / l.path.moves.len().max(1) as f32, l.path.moves.get(done.checked_sub(1)?)?.p))
    }

    fn arrange(&mut self) {
        let Some(Ok(l)) = &self.listing else { return };
        let mut order: Vec<usize> = (0..l.lines.len()).filter(|&k| {
            let n = &l.lines[k];
            // A line just edited stays in sight.
            (n.changed && self.selected == Some(k)) || (!self.only_changed || n.changed) && self.limits.iter().zip(n.at).all(|((on, a, b), v)| !on || (v >= a.min(*b) - 1e-9 && v <= a.max(*b) + 1e-9))
        }).collect();
        match self.sort {
            (Column::File, down) => if down { order.reverse() },
            (Column::Axis(a), down) => order.sort_by(|&i, &j| {
                let (x, y) = (l.lines[i].at[a], l.lines[j].at[a]);
                // Lines without a position always come last.
                x.is_nan().cmp(&y.is_nan()).then(if down { y.total_cmp(&x) } else { x.total_cmp(&y) })
            }),
        }
        self.order = order;
        self.arranged = true;
        self.follow = true;
    }

    fn select(&mut self, k: usize) {
        if self.draft.as_ref().is_some_and(|d| d.1 != d.2) {
            self.error = Some(tr("Apply or cancel the change first").into());
            return;
        }
        self.selected = Some(k);
        self.load_draft();
    }

    fn load_draft(&mut self) {
        self.draft = None;
        self.error = None;
        if let (Some(k), Some(Ok(l))) = (self.selected, &self.listing) {
            let from = l.lines[k].from;
            let near = l.lines[..k].iter().rposition(|n| n.from != from).map_or(0, |i| i + 1);
            let text = l.lines[near..].iter().take_while(|n| n.from == from).filter(|n| n.no.is_some()).map(|n| gcode::bare(&n.text)).collect::<Vec<_>>().join("\n");
            self.draft = Some((from, text.clone(), text));
        }
    }
}

impl App {
    /// Opens the G-code of a toolpath next to the block.
    pub fn view_gcode(&mut self, k: usize) {
        if let Some(op) = self.project.ops.get(k) {
            let face = op.face;
            self.go(Step::Export);
            self.viewer = Some(Viewer::new(k));
            self.turn_to(face);
            self.drawn = None;
        }
    }

    pub fn close_viewer(&mut self) {
        self.viewer = None;
        self.drawn = None;
    }

    /// Replaces a line of the calculated file by hand-written text, or restores it with None.
    /// Text the app cannot read back is refused, because it could not be checked or simulated.
    pub fn edit_line(&mut self, k: usize, from: usize, text: Option<&str>) -> Result<(), String> {
        let scene = self.current().ok_or(tr("Still calculating, please wait a moment"))?;
        let job = scene.jobs[k].clone()?;
        let name = self.name_of(k);
        let mut op = self.project.ops[k].clone();
        let base = self.project.gcode(&op, &job.path, &name)?;
        let stamp = gcode::stamp(&base);
        if op.edits.as_ref().is_some_and(|e| e.base != stamp) {
            return Err(tr("The toolpath has changed since these lines were edited").into());
        }
        let mut edits = op.edits.take().unwrap_or(Edits { base: stamp, lines: Default::default() });
        let old = base.lines().nth(from).map(gcode::bare).ok_or(tr("This line does not exist"))?;
        match text.map(|t| t.lines().map(|l| gcode::bare(l.trim())).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")) {
            Some(t) if t != old => {
                t.lines().try_for_each(gcode::check_line)?;
                edits.lines.insert(from, t);
            }
            _ => _ = edits.lines.remove(&from),
        }
        op.edits = (!edits.lines.is_empty()).then_some(edits);
        Listing::new(&self.project, &op, &job.path, &name)?;
        self.project.ops[k].edits = op.edits;
        Ok(())
    }

    /// Reads the file again whenever anything it depends on has changed.
    pub(super) fn refresh_viewer(&mut self) {
        let Some(v) = &self.viewer else { return };
        if self.step != Step::Export || v.op >= self.project.ops.len() {
            return self.close_viewer();
        }
        let now = Language::now();
        if v.built.as_ref().is_some_and(|b| b.0 == self.project && b.1 == now) {
            return;
        }
        let k = v.op;
        let Some(scene) = self.current() else { return };
        let list = scene.jobs[k].clone().and_then(|j| Listing::new(&self.project, &self.project.ops[k], &j.path, &self.name_of(k)));
        let project = self.project.clone();
        let v = self.viewer.as_mut().unwrap();
        // Stay at the same place, even when lines were added or removed before it.
        let place = v.selected.and_then(|s| Some(v.list()?.lines.get(s)?.from));
        v.selected = list.as_ref().ok().zip(place).and_then(|(l, f)| l.lines.iter().position(|n| n.from == f));
        if let Ok(l) = &list {
            for (a, r) in v.limits.iter_mut().enumerate().filter(|(_, r)| !r.0) {
                let all = l.lines.iter().map(|n| n.at[a]).filter(|v| !v.is_nan());
                (r.1, r.2) = all.fold((f64::MAX, f64::MIN), |m, v| (m.0.min(v), m.1.max(v)));
            }
        }
        v.listing = Some(list);
        v.built = Some((project, now));
        v.arranged = false;
        v.load_draft();
        self.drawn = None;
    }

    pub(super) fn gcode_panel(&mut self, ui: &mut Ui) {
        let Some(mut v) = self.viewer.take() else { return };
        let mut close = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{}.{}", self.name_of(v.op), self.project.post.extension)).size(16.0).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| close = ui.button(tr("Close")).clicked());
        });
        let mut edit = None;
        let edits = self.project.ops[v.op].edits.is_some();
        match &v.listing {
            None => hint(ui, tr("calculating")),
            Some(Err(e)) => _ = ui.label(RichText::new(e).color(BAD)),
            Some(Ok(l)) if l.stale => _ = ui.label(RichText::new(tr("This toolpath has changed since you edited its G-code, so your edits no longer fit. Undo that change or discard the edits. Until then it cannot be exported.")).color(BAD)),
            Some(Ok(l)) if l.edited > 0 => {
                ui.label(RichText::new(say!("Lines edited by hand: {}", l.edited)).color(ACCENT));
                l.warnings.iter().for_each(|w| _ = ui.label(RichText::new(w).color(BAD)));
            }
            _ => {}
        }
        if edits && ui.button(tr("Discard all edits…")).clicked() {
            self.ask = Some(Ask::DropEdits(v.op));
        }
        if v.list().is_some() {
            edit = v.table(ui);
        }
        if let (Some(k), Some(Ok(l))) = (v.selected, &v.listing) {
            if v.editing && !l.stale {
                let changed = l.lines[k].changed;
                if let Some((from, now, typed)) = &mut v.draft {
                    ui.add(egui::TextEdit::multiline(typed).font(egui::TextStyle::Monospace).desired_rows(3).desired_width(f32::INFINITY));
                    hint(ui, tr("One command per line. More lines are inserted here."));
                    ui.horizontal(|ui| {
                        if ui.add_enabled(typed != now, egui::Button::new(tr("Apply"))).clicked() {
                            edit = Some((*from, Some(typed.clone())));
                        }
                        if ui.add_enabled(typed != now, egui::Button::new(tr("Cancel"))).clicked() {
                            *typed = now.clone();
                            v.error = None;
                        }
                        if ui.add_enabled(!now.is_empty(), egui::Button::new(tr("Delete line"))).clicked() {
                            edit = Some((*from, Some(String::new())));
                        }
                        if ui.add_enabled(changed, egui::Button::new(tr("Restore line"))).clicked() {
                            edit = Some((*from, None));
                        }
                    });
                }
            }
        }
        if !v.editing && matches!(&v.listing, Some(Ok(l)) if !l.stale) && ui.button(tr("Edit G-code…")).clicked() {
            self.ask = Some(Ask::Edit);
        } else if v.editing && v.selected.is_none() {
            hint(ui, tr("Click a line to edit it."));
        }
        if let Some((from, text)) = edit {
            v.error = self.edit_line(v.op, from, text.as_deref()).err();
        }
        if let Some(e) = &v.error {
            ui.label(RichText::new(e).color(BAD));
        }
        if close { self.close_viewer() } else { self.viewer = Some(v) }
    }
}

impl Viewer {
    fn table(&mut self, ui: &mut Ui) -> Option<(usize, Option<String>)> {
        for (a, name) in AXES.into_iter().enumerate() {
            ui.horizontal(|ui| {
                let (on, from, to) = &mut self.limits[a];
                let mut new = ui.checkbox(on, say!("{} from", name)).changed();
                for (k, v) in [from, to].into_iter().enumerate() {
                    if k == 1 {
                        ui.label(tr("to"));
                    }
                    let r = ui.add_sized([110.0, 24.0], egui::DragValue::new(v).speed(0.05).max_decimals(3).suffix(" mm"));
                    if r.changed() {
                        *on = true;
                        new = true;
                    }
                }
                if a == 2 {
                    new |= ui.checkbox(&mut self.only_changed, tr("Only edited lines")).changed();
                }
                self.arranged &= !new;
            });
        }
        if !self.arranged {
            self.arrange();
        }
        let total = self.list().map_or(0, |l| l.lines.len());
        hint(ui, say!("{} of {} lines. Sorting and filtering only change this view, never the file.", self.order.len(), total));

        let width = ui.available_width() - 12.0;
        let right = |k: usize| width - 44.0 - 64.0 * (2 - k) as f32; // right edge of X, Y, Z
        let (head, _) = ui.allocate_exact_size(vec2(width, 24.0), egui::Sense::hover());
        let cells = [(Column::File, 0.0, 52.0, tr("Line")), (Column::Axis(0), right(0) - 60.0, right(0), "X"), (Column::Axis(1), right(1) - 60.0, right(1), "Y"), (Column::Axis(2), right(2) - 60.0, right(2), "Z")];
        for (c, a, b, name) in cells {
            let rect = egui::Rect::from_min_max(head.min + vec2(a, 0.0), egui::pos2(head.left() + b, head.bottom()));
            let r = ui.interact(rect, ui.scope_id().with(name), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tr("Click to sort, click again to reverse"));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, say!("Sort by {}", name)));
            let on = self.sort.0 == c;
            if on {
                // Points up for rising values.
                let (c, d) = (rect.right_center() - vec2(5.0, 0.0), if self.sort.1 { -3.0 } else { 3.0 });
                ui.painter().add(egui::Shape::convex_polygon(vec![c + vec2(-4.0, d), c + vec2(4.0, d), c - vec2(0.0, d)], ACCENT, egui::Stroke::NONE));
            }
            ui.painter().text(rect.right_center() - vec2(if on { 14.0 } else { 0.0 }, 0.0), egui::Align2::RIGHT_CENTER, name, egui::FontId::proportional(13.0), if on { ACCENT } else if r.hovered() { INK } else { SOFT });
            if r.clicked() {
                self.sort = (c, on && !self.sort.1);
                self.arranged = false;
            }
        }
        ui.painter().text(head.min + vec2(62.0, 12.0), egui::Align2::LEFT_CENTER, "G-code", egui::FontId::proportional(13.0), SOFT);
        ui.painter().text(egui::pos2(head.left() + width, head.center().y), egui::Align2::RIGHT_CENTER, "F", egui::FontId::proportional(13.0), SOFT);
        if !self.arranged {
            self.arrange();
        }

        // Arrow keys step through the lines as shown.
        let mut to = None;
        if ui.ctx().memory(|m| m.focused().is_none()) {
            let step = |i: &mut egui::InputState| i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) as isize - i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) as isize;
            let d = ui.input_mut(step);
            if d != 0 && !self.order.is_empty() {
                let at = self.selected.and_then(|s| self.order.iter().position(|k| *k == s));
                let n = at.map_or(0, |a| (a as isize + d).clamp(0, self.order.len() as isize - 1) as usize);
                to = Some(self.order[n]);
                self.follow = true;
            }
        }
        if let Some(k) = to {
            self.select(k);
        }

        let foot = if !self.editing { 44.0 } else if self.selected.is_some() { 162.0 } else { 34.0 } + if self.error.is_some() { 44.0 } else { 0.0 };
        let height = (ui.available_height() - foot).max(80.0);
        let mut area = egui::ScrollArea::vertical().id_salt("gcode").auto_shrink([false, false]).max_height(height);
        if std::mem::take(&mut self.follow) {
            let at = self.selected.and_then(|s| self.order.iter().position(|k| *k == s)).unwrap_or(0);
            area = area.vertical_scroll_offset((at as f32 * ROW - height / 2.0).max(0.0));
        }
        let mut hit = None;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let l = self.list().unwrap();
            area.show_rows(ui, ROW, self.order.len(), |ui, rows| {
                for k in rows.filter_map(|r| self.order.get(r).copied()) {
                    let n = &l.lines[k];
                    let (rect, r) = ui.allocate_exact_size(vec2(width, ROW), egui::Sense::click());
                    let on = self.selected == Some(k);
                    let label = n.no.map_or_else(|| say!("deleted: {}", n.text), |i| format!("{i}: {}", n.text));
                    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, &label));
                    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
                    if on || r.hovered() {
                        p.rect_filled(rect, 3.0, if on { CHOSEN } else { RAISED });
                    }
                    let mono = egui::FontId::monospace(12.0);
                    let put = |x: f32, s: String, c| p.text(egui::pos2(rect.left() + x, rect.center().y), egui::Align2::RIGHT_CENTER, s, mono.clone(), c);
                    put(52.0, n.no.map_or("–".into(), |i| i.to_string()), if n.changed { ACCENT } else { SOFT });
                    // The same colours as the lines on the block.
                    let c = match n.kind {
                        _ if n.no.is_none() => SOFT,
                        _ if n.changed => ACCENT,
                        Some(Kind::Rapid) => Color32::from_rgb(242, 128, 100),
                        Some(Kind::Plunge) => Color32::from_rgb(250, 210, 90),
                        Some(Kind::Cut) => INK,
                        None => SOFT,
                    };
                    let code = egui::Rect::from_min_max(rect.min + vec2(62.0, 0.0), egui::pos2(rect.left() + right(0) - 60.0, rect.bottom()));
                    let t = p.with_clip_rect(code.intersect(ui.clip_rect())).text(code.left_center(), egui::Align2::LEFT_CENTER, &n.text, mono.clone(), c);
                    if n.no.is_none() {
                        p.line_segment([t.left_center(), t.right_center()], egui::Stroke::new(1.0, SOFT));
                    }
                    for a in 0..3 {
                        if !n.at[a].is_nan() {
                            put(right(a), format!("{:.3}", n.at[a] + 0.0), INK);
                        }
                    }
                    if matches!(n.kind, Some(Kind::Cut | Kind::Plunge)) {
                        put(width, format!("{:.0}", n.feed), SOFT);
                    }
                    if r.on_hover_text(&n.text).clicked() {
                        hit = Some(k);
                    }
                }
            });
        });
        if let Some(k) = hit {
            self.select(k);
        }
        None
    }
}
