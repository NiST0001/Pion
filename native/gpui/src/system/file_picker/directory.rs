//! Local directory snapshots and selection in display order. Only scan() touches disk.
use std::{collections::BTreeSet, fs, io, path::{Component, Path, PathBuf}};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    #[cfg(any(feature = "creation", test))]
    File,
    Files,
    Directory,
}

pub(super) struct Entry {
    pub path: PathBuf,
    pub folder: bool,
    search: String,
}

pub(super) struct Listing {
    pub path: PathBuf,
    entries: Vec<Entry>,
    target: Option<PathBuf>,
}

pub(super) fn scan(mut path: PathBuf, mode: Mode) -> io::Result<Listing> {
    if path.components().any(|c| c == Component::ParentDir) {
        path = fs::canonicalize(path)?;
    }
    let mut target = None;
    let dir = match fs::read_dir(&path) {
        Ok(dir) => dir,
        Err(error) if mode != Mode::Directory && error.kind() == io::ErrorKind::NotADirectory && path.is_file() => {
            target = Some(path.clone());
            path.pop();
            fs::read_dir(&path)?
        }
        Err(error) => return Err(error),
    };
    let mut entries = Vec::new();
    for child in dir {
        let child = child?;
        let mut kind = child.file_type()?;
        if kind.is_symlink() {
            let Ok(meta) = fs::metadata(child.path()) else { continue };
            kind = meta.file_type();
        }
        let folder = kind.is_dir();
        if !folder && (mode == Mode::Directory || !kind.is_file()) { continue; }
        entries.push(Entry { path: child.path(), folder, search: child.file_name().to_string_lossy().to_lowercase() });
    }
    entries.sort_unstable_by(|a, b| b.folder.cmp(&a.folder).then_with(|| a.search.cmp(&b.search))
        .then_with(|| a.path.cmp(&b.path)));
    Ok(Listing { path, entries, target })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Visit { Open, Back, Forward, Refresh }

pub(super) struct Directory {
    pub mode: Mode,
    pub path: PathBuf,
    pub hidden: bool,
    pub cursor: Option<usize>,
    pub back: Vec<PathBuf>,
    pub forward: Vec<PathBuf>,
    entries: Vec<Entry>,
    visible: Vec<usize>,
    selected: BTreeSet<usize>,
    anchor: Option<usize>,
}

impl Directory {
    pub fn new(mode: Mode) -> Self {
        Self { mode, path: PathBuf::new(), hidden: false, cursor: None, back: vec![], forward: vec![],
            entries: vec![], visible: vec![], selected: BTreeSet::new(), anchor: None }
    }

    pub fn resolve(&self, address: &str, home: &Path) -> PathBuf {
        let path = Path::new(address);
        if let Ok(relative) = path.strip_prefix("~") { return home.join(relative); }
        if self.path.as_os_str().is_empty() { home.join(path) } else { self.path.join(path) }
    }

    // Commit history only after a successful read. A failed address keeps the current list intact.
    pub fn accept(&mut self, listing: Listing, visit: Visit, query: &str) {
        let old = std::mem::replace(&mut self.path, listing.path);
        if old != self.path && !old.as_os_str().is_empty() {
            match visit {
                Visit::Back => { self.back.pop(); self.forward.push(old.clone()); }
                Visit::Forward => { self.forward.pop(); self.back.push(old.clone()); }
                Visit::Open | Visit::Refresh => { self.forward.clear(); self.back.push(old.clone()); }
            }
        }
        self.entries = listing.entries;
        let target = listing.target;
        if let Some(file) = &target && file.file_name().is_some_and(|s| s.as_encoded_bytes().starts_with(b".")) {
            self.hidden = true;
        }
        self.filter(query);
        if let Some(file) = target {
            if let Some(i) = self.find(&file) { self.pick(i, false, false); }
        } else if old.parent() == Some(self.path.as_path()) {
            self.cursor = self.find(&old);
        }
    }

    fn find(&self, path: &Path) -> Option<usize> {
        self.visible.iter().position(|&i| self.entries[i].path == path)
    }

    pub fn filter(&mut self, query: &str) {
        let query = query.to_lowercase();
        self.visible.clear();
        self.visible.extend(self.entries.iter().enumerate().filter_map(|(i, entry)| {
            ((self.hidden || !entry.search.starts_with('.')) && entry.search.contains(&query)).then_some(i)
        }));
        self.cursor = (!query.is_empty() && self.len() > 0).then_some(0);
        self.selected.clear();
        self.anchor = None;
    }

    pub fn len(&self) -> usize { self.visible.len() }
    pub fn entry(&self, row: usize) -> &Entry { &self.entries[self.visible[row]] }
    pub fn selected(&self, row: usize) -> bool { self.selected.contains(&row) }
    pub fn count(&self) -> usize { self.selected.len() }

    fn selectable(&self, row: usize) -> bool {
        self.entry(row).folder == (self.mode == Mode::Directory)
    }

    pub fn pick(&mut self, row: usize, additive: bool, range: bool) {
        let multi = self.mode == Mode::Files;
        let anchor = self.anchor.or(self.cursor).unwrap_or(row);
        self.cursor = Some(row);
        if !multi || !additive { self.selected.clear(); }
        if multi && range {
            self.anchor = Some(anchor);
            for i in anchor.min(row)..=anchor.max(row) {
                if self.selectable(i) { self.selected.insert(i); }
            }
        } else {
            self.anchor = Some(row);
            if self.selectable(row) && !self.selected.insert(row) { self.selected.remove(&row); }
        }
    }

    pub fn select_all(&mut self) {
        if self.mode == Mode::Files {
            self.selected = (0..self.len()).filter(|&i| self.selectable(i)).collect();
        }
    }

    pub fn choice(&self) -> Option<&Path> {
        if let Some(&i) = self.selected.first() { return Some(&self.entry(i).path); }
        (self.mode == Mode::Directory && !self.path.as_os_str().is_empty()).then_some(&self.path)
    }

    pub fn paths(&self) -> Vec<PathBuf> {
        if self.selected.is_empty() { return self.choice().map(Path::to_owned).into_iter().collect(); }
        self.selected.iter().map(|&i| self.entry(i).path.clone()).collect()
    }
}
