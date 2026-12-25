//! What the user sets once for all projects, and the files it is kept in.
use crate::{gcode, lang::{GIVEN, Language, say}, project::*, sim::Machine};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub language: Language,
    /// Never empty after `load`.
    #[serde(default)]
    pub materials: Vec<Material>,
    #[serde(default)]
    pub machine: Machine,
    /// What new projects start with, once the user has chosen that.
    #[serde(default)]
    pub start: Option<Start>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Start {
    pub stock: Stock,
    pub zero: [Zero; 2],
    pub flip: Flip,
    /// Name of the controller.
    pub post: String,
}

impl Start {
    pub fn of(p: &Project) -> Start {
        Start { stock: p.stock.clone(), zero: p.zero, flip: p.flip, post: p.post.name.clone() }
    }
}

impl Settings {
    /// Reads the settings and makes language and machine count for the whole program.
    pub fn load(path: Option<&Path>) -> (Settings, Option<String>) {
        let (s, aside) = read::<Settings>(path);
        let mut s = s.unwrap_or(Settings { language: Language::now(), materials: vec![], machine: Machine::default(), start: None });
        s.language.set();
        s.machine.set();
        s.machine = Machine::now();
        // Only now, because the starter names depend on the language.
        if s.materials.is_empty() {
            s.materials = default_materials();
        }
        (s, aside.map(|a| say!("The settings were damaged. They were kept as {} and reset.", a)))
    }

    /// An empty project. `post` is used while the user has not chosen a start.
    pub fn new_project(&self, post: Option<&gcode::Post>) -> Project {
        let mut p = Project::default();
        p.stock.material = self.materials[0].clone();
        if let Some(post) = post {
            p.post = post.clone();
        }
        if let Some(s) = &self.start {
            (p.stock, p.zero, p.flip) = (s.stock.clone(), s.zero, s.flip);
            p.post = gcode::posts().into_iter().find(|x| x.name == s.post).unwrap_or(p.post);
        }
        p
    }

    /// Names given by the app change along with the language; names typed by the user stay.
    pub fn rename(from: Language, to: Language, name: &mut String) {
        if let Some(k) = GIVEN.iter().find(|k| from.text(k) == name) {
            *name = to.text(k).into();
        }
    }
}

/// Reads a file. A damaged one is set aside, never overwritten; its new place is returned.
pub fn read<T: DeserializeOwned>(path: Option<&Path>) -> (Option<T>, Option<String>) {
    let Some((p, text)) = path.and_then(|p| Some((p, std::fs::read_to_string(p).ok()?))) else { return (None, None) };
    match serde_json::from_str(&text) {
        Ok(v) => (Some(v), None),
        Err(_) => {
            let aside = p.with_extension("damaged.json");
            let _ = std::fs::rename(p, &aside);
            (None, Some(aside.display().to_string()))
        }
    }
}

/// Writes next to the file first, so a crash never leaves half of it.
pub fn write<T: Serialize>(path: Option<&Path>, value: &T) -> Result<(), String> {
    let p = path.ok_or("no home folder")?;
    let e = |e: std::io::Error| e.to_string();
    std::fs::create_dir_all(p.parent().ok_or("no folder")?).map_err(e)?;
    let part = p.with_extension("part");
    std::fs::write(&part, serde_json::to_string_pretty(value).map_err(|e| e.to_string())?).map_err(e)?;
    std::fs::rename(&part, p).map_err(e)
}
