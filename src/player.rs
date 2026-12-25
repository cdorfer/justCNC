//! Plays the whole job back in machine time, removing material on both sides of the block.
use crate::{P3, grid::Grid, ops::Kind, project::{Face, Job}, sim, tool::Tool};
use std::{collections::BTreeMap, sync::Arc};

pub struct Step {
    /// Index of the operation in the project.
    pub op: usize,
    pub name: String,
    pub face: Face,
    pub tool: Tool,
    pub job: Arc<Job>,
    /// Seconds since the start of the job.
    pub start: f64,
    pub end: f64,
    /// Seconds since the start of this step at which each move ends.
    times: Vec<f64>,
}

pub struct Player {
    pub steps: Vec<Step>,
    pub total: f64,
    pub playing: bool,
    pub speed: f64,
    t: f64,
    /// Front and back, each in its own setup.
    stock: [Grid; 2],
    /// Times of the snapshots that make jumping back quick.
    marks: Vec<f64>,
    saved: BTreeMap<usize, [Arc<Vec<f32>>; 2]>,
    /// The latest snapshot of each side, while that side has not changed since.
    kept: [Option<Arc<Vec<f32>>>; 2],
}

pub struct Now {
    pub step: usize,
    /// Moves of this step that are finished.
    pub moves: usize,
    pub at: P3,
    pub kind: Kind,
}

impl Player {
    pub fn new(blank: Grid, jobs: Vec<(usize, String, Face, Tool, Arc<Job>)>) -> Player {
        let mut start = 0.0;
        let steps: Vec<Step> = jobs
            .into_iter()
            .map(|(op, name, face, tool, job)| {
                let times = sim::move_times(&job.path, &tool);
                let end = start + times.last().copied().unwrap_or(0.0);
                let s = Step { op, name, face, tool, job, start, end, times };
                start = end;
                s
            })
            .collect();
        let total = start;
        let mut marks: Vec<f64> = (0..24).map(|k| total * k as f64 / 24.0).chain(steps.iter().map(|s| s.start)).collect();
        marks.sort_by(f64::total_cmp);
        marks.dedup();
        let whole = Arc::new(blank.z.clone());
        let saved = BTreeMap::from([(0, [whole.clone(), whole.clone()])]);
        Player { steps, total, playing: false, speed: 60.0, t: 0.0, stock: [blank.clone(), blank], marks, saved, kept: [Some(whole.clone()), Some(whole)] }
    }

    pub fn time(&self) -> f64 {
        self.t
    }
    pub fn stock(&self) -> &[Grid; 2] {
        &self.stock
    }

    fn step_at(&self, t: f64) -> usize {
        self.steps.partition_point(|s| s.start <= t).saturating_sub(1)
    }

    /// (index of the running move, tool position) at a time within a step.
    fn locate(s: &Step, local: f64) -> (usize, P3) {
        let moves = &s.job.path.moves;
        let k = s.times.partition_point(|t| *t <= local);
        let (from, t0) = if k == 0 { ([0.0, 0.0, s.job.path.safe], 0.0) } else { (moves[k - 1].p, s.times[k - 1]) };
        match moves.get(k) {
            None => (k, from),
            Some(m) => {
                let f = ((local - t0) / (s.times[k] - t0)).clamp(0.0, 1.0);
                (k, std::array::from_fn(|i| from[i] + (m.p[i] - from[i]) * f))
            }
        }
    }

    pub fn now(&self) -> Now {
        let step = self.step_at(self.t);
        let s = &self.steps[step];
        let (moves, at) = Self::locate(s, self.t - s.start);
        let list = &s.job.path.moves;
        Now { step, moves, at, kind: list.get(moves).or(list.last()).map_or(Kind::Rapid, |m| m.kind) }
    }

    fn carve(&mut self, a: f64, b: f64) {
        for s in self.steps.iter().filter(|s| s.end > a && s.start < b) {
            let (la, lb) = ((a - s.start).max(0.0), (b - s.start).min(s.end - s.start));
            let ((ka, mut from), (kb, end)) = (Self::locate(s, la), Self::locate(s, lb));
            let mut segs = vec![];
            for m in &s.job.path.moves[ka..kb.max(ka)] {
                segs.push((from, m.p));
                from = m.p;
            }
            segs.push((from, end));
            self.kept[s.face as usize] = None;
            sim::carve_segments(&mut self.stock[s.face as usize], &segs, &s.tool);
        }
    }

    /// Goes to any time. Returns whether the material changed.
    pub fn seek(&mut self, t: f64) -> bool {
        let t = if t.is_finite() { t.clamp(0.0, self.total) } else { 0.0 };
        if t == self.t {
            return false;
        }
        if t < self.t {
            let limit = self.marks.partition_point(|m| *m <= t);
            let (k, z) = self.saved.range(..limit).next_back().expect("the untouched block is always saved");
            for f in 0..2 {
                self.stock[f].z.copy_from_slice(&z[f]);
                self.kept[f] = Some(z[f].clone());
            }
            self.t = self.marks[*k];
        }
        while self.t < t {
            let k = self.marks.partition_point(|m| *m <= self.t);
            let to = self.marks.get(k).copied().filter(|m| *m <= t);
            self.carve(self.t, to.unwrap_or(t));
            self.t = to.unwrap_or(t);
            if to.is_some() {
                if !self.saved.contains_key(&k) {
                    // A side that did not change shares its snapshot with the one before.
                    let both = [0, 1].map(|f: usize| self.kept[f].get_or_insert_with(|| Arc::new(self.stock[f].z.clone())).clone());
                    self.saved.insert(k, both);
                }
            }
        }
        true
    }

    /// Moves on by real seconds. Returns whether the material changed.
    pub fn tick(&mut self, dt: f64) -> bool {
        if !self.playing {
            return false;
        }
        let changed = self.seek(self.t + dt * self.speed);
        self.playing = self.t < self.total;
        changed
    }

    pub fn toggle(&mut self) -> bool {
        self.playing = !self.playing;
        self.playing && self.t >= self.total && self.seek(0.0)
    }

    /// Start of the next operation, or the end of the job.
    pub fn next(&self) -> f64 {
        self.steps[self.step_at(self.t)].end
    }

    /// Start of this operation, or of the one before when already close to it.
    pub fn previous(&self) -> f64 {
        let k = self.step_at(self.t);
        if self.t - self.steps[k].start > self.total * 0.005 { self.steps[k].start } else { self.steps[k.saturating_sub(1)].start }
    }
}
