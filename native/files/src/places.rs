//! Folder shortcuts are keyed by the original path. Labels never participate in navigation.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Display { Icons, #[default] Both, Text }

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Favorite {
    pub path: PathBuf,
    pub name: String,
    pub color: u32,
    pub icon: String,
    pub show_path: bool,
    #[serde(default)]
    pub group: String,
}

impl Favorite {
    pub fn label(&self) -> String {
        if self.show_path { self.path.to_string_lossy().replace(char::is_control, " ") }
        else { self.name.clone() }
    }
}

#[derive(Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Places {
    pub display: Display,
    pub folders: Vec<Favorite>,
}

pub enum PlaceEdit {
    Display(Display),
    Save(Favorite),
    Remove(PathBuf),
    Reorder { path: PathBuf, target: PathBuf },
}

impl Places {
    pub fn find(&self, path: &Path) -> Option<&Favorite> {
        self.folders.iter().find(|f| f.path == path)
    }

    pub fn apply(&mut self, edit: PlaceEdit) {
        match edit {
            PlaceEdit::Display(display) => self.display = display,
            PlaceEdit::Save(folder) => match self.folders.iter_mut().find(|f| f.path == folder.path) {
                Some(old) => *old = folder,
                None => self.folders.push(folder),
            },
            PlaceEdit::Remove(path) => self.folders.retain(|f| f.path != path),
            PlaceEdit::Reorder { path, target } => {
                if let (Some(from), Some(to)) = (self.folders.iter().position(|f| f.path == path),
                    self.folders.iter().position(|f| f.path == target)) {
                    let mut moved = self.folders.remove(from);
                    if let Some(next) = self.find(&target) { moved.group = next.group.clone(); }
                    self.folders.insert(to, moved);
                }
            }
        }
    }

    /// Preserve first occurrence order of groups, and manual order within each group.
    pub fn grouped(&self) -> Vec<(&str, Vec<usize>)> {
        let mut indexes = std::collections::HashMap::new();
        let mut groups: Vec<(&str, Vec<usize>)> = vec![];
        for (i, f) in self.folders.iter().enumerate() {
            let slot = indexes.entry(f.group.as_str()).or_insert_with(|| {
                groups.push((&f.group, vec![]));
                groups.len() - 1
            });
            groups[*slot].1.push(i);
        }
        groups
    }
}
