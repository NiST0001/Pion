//! Local directory snapshots, ordering and selection in display order.
use crate::watch::Watch;
#[cfg(windows)]
use std::os::windows::fs::MetadataExt;
#[cfg(target_os = "macos")]
use std::os::macos::fs::MetadataExt;
use std::{cmp::Ordering, collections::HashSet, sync::atomic::{AtomicBool, Ordering::Relaxed}, time::SystemTime};
use std::{collections::BTreeSet, fs, io, path::{Component, Path, PathBuf}, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    File,
    Files,
    Directory,
}

pub struct Entry {
    pub path: PathBuf,
    pub folder: bool,
    pub search: String,
    pub kind: String,
    pub bytes: u64,
    pub modified: Option<SystemTime>,
    pub link: bool,
    pub hidden: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Sort { #[default] Name, Kind, Size, Modified }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Group { #[default] None, Kind, Size, Day, Initial }

#[derive(Clone, Default, PartialEq)]
pub struct Query {
    pub sort: Sort,
    pub reverse: bool,
    pub group: Group,
    pub folders: Option<bool>,
    pub extensions: Vec<String>,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    pub since: Option<SystemTime>,
    pub until: Option<SystemTime>,
}

impl Query {
    fn matches(&self, e: &Entry) -> bool {
        self.folders.is_none_or(|f| f == e.folder)
            && (self.extensions.is_empty() || !e.folder && self.extensions.contains(&e.kind))
            && self.min_size.is_none_or(|n| !e.folder && e.bytes >= n)
            && self.max_size.is_none_or(|n| !e.folder && e.bytes <= n)
            && self.since.is_none_or(|t| e.modified.is_some_and(|m| m >= t))
            && self.until.is_none_or(|t| e.modified.is_some_and(|m| m < t))
    }

    fn compare(&self, a: &Entry, b: &Entry) -> Ordering {
        let order = match self.sort {
            Sort::Name => Ordering::Equal, Sort::Kind => a.kind.cmp(&b.kind),
            Sort::Size => a.bytes.cmp(&b.bytes), Sort::Modified => a.modified.cmp(&b.modified),
        }.then_with(|| a.search.cmp(&b.search)).then_with(|| a.path.cmp(&b.path));
        b.folder.cmp(&a.folder).then(if self.reverse { order.reverse() } else { order })
    }
}

impl Entry {
    pub fn day(&self) -> String {
        self.modified.map(|t| chrono::DateTime::<chrono::Local>::from(t).format("%Y-%m-%d").to_string()).unwrap_or_default()
    }
    fn group(&self, group: Group) -> String {
        if self.folder && matches!(group, Group::Size | Group::Kind) { return "文件夹".into(); }
        match group {
            Group::None => String::new(),
            Group::Day => self.day(),
            Group::Initial => self.search.chars().next().map(|ch| ch.to_uppercase().to_string()).unwrap_or_default(),
            Group::Kind => self.kind.to_uppercase(),
            Group::Size => match self.bytes {
                0 => "0 · 空文件", 1..1024 => "1 · 小于 1 KiB", 1024..1048576 => "2 · 1 KiB–1 MiB",
                1048576..1073741824 => "3 · 1 MiB–1 GiB", _ => "4 · 1 GiB 以上",
            }.into(),
        }
    }
}

pub struct Section { pub label: String, pub first: usize, pub len: usize }

// The file list and the address preview filter the same snapshot independently.
#[derive(Default)]
pub struct Rows {
    pub entries: Arc<[Entry]>,
    visible: Vec<usize>,
    pub sections: Vec<Section>,
}

impl Rows {
    pub fn filter(&mut self, hidden: bool, matches: impl Fn(&Entry) -> bool) {
        self.sections.clear();
        self.visible.clear();
        self.visible.extend(self.entries.iter().enumerate().filter_map(|(i, entry)| {
            ((hidden || !entry.hidden) && matches(entry)).then_some(i)
        }));
    }

    pub fn query(&mut self, hidden: bool, search: &str, query: &Query) {
        let search = search.to_lowercase();
        self.filter(hidden, |e| e.search.contains(&search) && query.matches(e));
        let entries = &self.entries;
        if query.sort != Sort::Name || query.reverse {
            self.visible.sort_unstable_by(|&a, &b| query.compare(&entries[a], &entries[b]));
        }
        if query.group != Group::None {
            let mut groups = std::collections::BTreeMap::<String, Vec<usize>>::new();
            for index in self.visible.drain(..) {
                groups.entry(entries[index].group(query.group)).or_default().push(index);
            }
            if query.group == Group::Day {
                for (label, rows) in groups.into_iter().rev() { self.section(label, rows); }
            } else {
                for (label, rows) in groups { self.section(label, rows); }
            }
        }
    }
    fn section(&mut self, label: String, rows: Vec<usize>) {
        self.sections.push(Section { label, first: self.len(), len: rows.len() });
        self.visible.extend(rows);
    }

    pub fn len(&self) -> usize { self.visible.len() }
    pub fn entry(&self, row: usize) -> &Entry { &self.entries[self.visible[row]] }
    pub fn find(&self, path: &Path) -> Option<usize> {
        self.visible.iter().position(|&i| self.entries[i].path == path)
    }
}

pub struct Listing {
    pub path: PathBuf,
    pub entries: Arc<[Entry]>,
    target: Option<PathBuf>,
    pub watch: Option<Watch>,
    pub skipped: usize,
}

pub fn scan(path: PathBuf, mode: Mode) -> io::Result<Listing> {
    scan_tree(path, mode, false, None, &AtomicBool::new(false))
}

pub fn scan_tree(mut path: PathBuf, mode: Mode, recursive: bool, watch: Option<Watch>, cancel: &AtomicBool) -> io::Result<Listing> {
    #[cfg(windows)]
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        path = std::path::absolute(path)?;
    }
    #[cfg(unix)]
    if path.components().any(|c| c == Component::ParentDir) {
        path = fs::canonicalize(path)?;
    }
    let mut target = None;
    let dir = match fs::read_dir(&path) {
        Ok(dir) => dir,
        Err(error) if mode != Mode::Directory && (cfg!(windows) || error.kind() == io::ErrorKind::NotADirectory) && path.is_file() => {
            target = Some(path.clone());
            path.pop();
            fs::read_dir(&path)?
        }
        Err(error) => return Err(error),
    };
    let mut entries = Vec::new();
    let mut skipped = 0;
    let mut pending = vec![(path.clone(), false)];
    let mut first = Some(dir);
    while let Some((base, parent_hidden)) = pending.pop() {
        if let Some(watch) = &watch && watch.add(&base).is_err() { skipped += 1; }
        let dir = match first.take().map(Ok).unwrap_or_else(|| fs::read_dir(&base)) {
            Ok(d) => d, Err(_) => { skipped += 1; continue; }
        };
        for child in dir {
            if cancel.load(Relaxed) { return Err(io::ErrorKind::Interrupted.into()); }
            let Ok(child) = child else { skipped += 1; continue };
            let file = child.path();
            let Ok(meta) = child.metadata() else { skipped += 1; continue };
            let link = meta.is_symlink();
            let folder = meta.is_dir() || link && file.is_dir();
            let search = child.file_name().to_string_lossy().to_lowercase();
            let hidden = parent_hidden || search.starts_with('.');
            #[cfg(windows)]
            let hidden = hidden || meta.file_attributes() & 0x02 != 0; // FILE_ATTRIBUTE_HIDDEN
            #[cfg(target_os = "macos")]
            let hidden = hidden || meta.st_flags() & libc::UF_HIDDEN != 0;
            if recursive && folder && !link { pending.push((file.clone(), hidden)); }
            if !folder && (mode == Mode::Directory || !meta.is_file() && !(link && file.is_file())) { continue; }
            let kind = if folder { "文件夹".into() } else {
                file.extension().map_or_else(|| "文件".into(), |s| s.to_string_lossy().to_lowercase())
            };
            entries.push(Entry { path: file, folder, search, kind, link, hidden,
                bytes: meta.len(), modified: meta.modified().ok() });
        }
    }
    // A typed file can resolve on a case-insensitive volume with different spelling.
    #[cfg(any(windows, target_os = "macos"))]
    if let Some(file) = &mut target && !entries.iter().any(|e| e.path == *file) {
        let name = file.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        if let Some(e) = entries.iter().find(|e| !e.folder && e.search == name && e.path.parent() == Some(&path)) {
            *file = e.path.clone();
        }
    }
    entries.sort_unstable_by(|a, b| b.folder.cmp(&a.folder).then_with(|| a.search.cmp(&b.search))
        .then_with(|| a.path.cmp(&b.path)));
    Ok(Listing { path, entries: entries.into(), target, watch, skipped })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Visit { Open, Back, Forward, Refresh }

pub struct Directory {
    pub mode: Mode,
    pub path: PathBuf,
    pub hidden: bool,
    pub cursor: Option<usize>,
    pub back: Vec<PathBuf>,
    pub forward: Vec<PathBuf>,
    pub rows: Rows,
    pub query: Query,
    pub watch: Option<Watch>,
    selected: BTreeSet<usize>,
    anchor: Option<usize>,
}

impl Directory {
    pub fn new(mode: Mode) -> Self {
        Self { mode, path: PathBuf::new(), hidden: false, cursor: None, back: vec![], forward: vec![],
            rows: Rows::default(), query: Query::default(), watch: None, selected: BTreeSet::new(), anchor: None }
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
        self.watch = listing.watch;
        self.rows.entries = listing.entries;
        let target = listing.target;
        if let Some(file) = &target && self.rows.entries.iter().any(|e| e.hidden && e.path == *file) {
            self.hidden = true;
        }
        self.filter(query);
        if let Some(file) = target {
            if self.rows.find(&file).is_none() {
                self.query = Query { sort: self.query.sort, reverse: self.query.reverse, group: self.query.group, ..Query::default() };
                self.filter(query);
            }
            if let Some(i) = self.rows.find(&file) { self.pick(i, false, false); }
        } else if old.parent() == Some(self.path.as_path()) {
            self.cursor = self.rows.find(&old);
        }
    }

    pub fn filter(&mut self, query: &str) {
        self.rows.query(self.hidden, query, &self.query);
        self.cursor = (!query.is_empty() && self.len() > 0).then_some(0);
        self.selected.clear();
        self.anchor = None;
    }

    pub fn len(&self) -> usize { self.rows.len() }
    pub fn entry(&self, row: usize) -> &Entry { self.rows.entry(row) }
    pub fn selected(&self, row: usize) -> bool { self.selected.contains(&row) }

    pub fn marked_rows(&self) -> impl Iterator<Item = usize> + '_ { self.selected.iter().copied() }

    /// Management may select both folders and files; paths() narrows this to the caller's mode.
    pub fn marks(&self) -> Vec<PathBuf> {
        self.selected.iter().map(|&i| self.entry(i).path.clone()).collect()
    }

    pub fn restore(&mut self, paths: &[PathBuf], cursor: Option<&Path>) {
        let keys: HashSet<_> = paths.iter().collect();
        self.selected = (0..self.len()).filter(|&i| keys.contains(&self.entry(i).path)).collect();
        self.cursor = cursor.and_then(|path| self.rows.find(path));
        self.anchor = self.cursor;
    }

    pub fn mark(&mut self, rows: impl IntoIterator<Item = usize>) {
        self.selected = rows.into_iter().collect();
        self.cursor = self.selected.last().copied();
        self.anchor = self.selected.first().copied();
    }

    pub fn count(&self) -> usize { self.selected.len() }
    pub fn has_choice(&self) -> bool { self.selected.iter().any(|&i| self.selectable(i)) }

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
                self.selected.insert(i);
            }
        } else {
            self.anchor = Some(row);
            if !self.selected.insert(row) { self.selected.remove(&row); }
        }
    }

    pub fn select_all(&mut self) {
        if self.mode == Mode::Files {
            self.selected = (0..self.len()).filter(|&i| self.selectable(i)).collect();
        }
    }

    pub fn choice(&self) -> Option<&Path> {
        if let Some(&i) = self.selected.iter().find(|&&i| self.selectable(i)) { return Some(&self.entry(i).path); }
        (self.mode == Mode::Directory && self.selected.is_empty() && !self.path.as_os_str().is_empty()).then_some(&self.path)
    }

    pub fn paths(&self) -> Vec<PathBuf> {
        if self.mode != Mode::Files { return self.choice().map(Path::to_owned).into_iter().collect(); }
        self.selected.iter().filter(|&&i| self.selectable(i)).map(|&i| self.entry(i).path.clone()).collect()
    }
}
