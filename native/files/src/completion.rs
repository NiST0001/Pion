//! Address editing is independent of navigation, selection and the window.
use super::directory::{Entry, Rows};
use std::path::{PathBuf, is_separator};

// Keep the spelling the user typed, including ~/ and ../, even when scan resolves it.
pub fn parent(address: &str) -> &str {
    let start = address.rfind(is_separator).map_or(0, |i| i + 1);
    #[cfg(windows)]
    let start = match std::path::Path::new(address).parent() {
        None => return address, // Drive or UNC root.
        Some(path) => start.max(path.as_os_str().len()), // D:leaf
    };
    if address == "~" || &address[start..] == ".." { address } else { &address[..start] }
}

fn slash(base: &str) -> &'static str {
    if cfg!(windows) && (base.ends_with(':') || base.rfind(is_separator).is_some_and(|i| base.as_bytes()[i] == b'\\')) { "\\" } else { "/" }
}

// D:leaf is relative to the drive's working directory; D:\leaf starts at its root.
fn separator(base: &str, address: &str) -> &'static str {
    if base.is_empty() || base.ends_with(is_separator)
        || cfg!(windows) && base.ends_with(':') && base != address { "" } else { slash(base) }
}

fn name(entry: &Entry) -> Option<&str> {
    // Only suggest names that round-trip through the single-line address field.
    entry.path.file_name()?.to_str().filter(|name| !name.contains(['\r', '\n']))
}

#[derive(Default)]
pub struct Preview {
    pub parent: PathBuf,
    pub rows: Rows,
    pub cursor: Option<usize>,
    pub loading: bool,
    pub tab_requested: bool,
    pub address: String,
    common: Option<String>,
}

impl Preview {
    pub fn new(parent: PathBuf) -> Self { Self { parent, ..Self::default() } }

    pub fn filter(&mut self, hidden: bool) {
        self.cursor = None;
        let base = parent(&self.address);
        let leaf = &self.address[base.len()..];
        let prefix = leaf.to_lowercase();
        self.rows.filter(hidden || prefix.starts_with('.'), |entry| {
            entry.search.starts_with(&prefix) && name(entry).is_some()
        });
        let separator = separator(base, &self.address);
        self.common = if !separator.is_empty() {
            Some(format!("{base}{separator}"))
        } else if self.rows.len() > 1 {
            // Compare actual names, not their lowercased search keys. A shared UTF-8
            // byte prefix may end in the middle of a character.
            let mut shared = name(self.rows.entry(0)).unwrap();
            for i in 1..self.rows.len() {
                let other = name(self.rows.entry(i)).unwrap();
                let n = shared.bytes().zip(other.bytes()).take_while(|(a, b)| a == b).count();
                shared = &shared[..shared.floor_char_boundary(n)];
                if shared.len() <= leaf.len() { break; }
            }
            (shared.len() > leaf.len()).then(|| format!("{base}{shared}"))
        } else { None };
    }

    pub fn candidate(&self, row: usize) -> String {
        let entry = self.rows.entry(row);
        let name = name(entry).unwrap();
        let base = parent(&self.address);
        let separator = separator(base, &self.address);
        let suffix = if entry.folder { slash(base) } else { "" };
        format!("{base}{separator}{name}{suffix}")
    }

    pub fn highlighted(&self) -> Option<usize> {
        self.cursor.or_else(|| (self.common.is_none() && self.rows.len() > 0).then_some(0))
    }

    pub fn suggestion(&self) -> Option<String> {
        self.highlighted().map(|i| self.candidate(i)).or_else(|| self.common.clone())
    }

    pub fn step(&mut self, up: bool) {
        let n = self.rows.len();
        let at = self.highlighted();
        self.cursor = Some(if up { (at.unwrap_or(0) + n - 1) % n } else { at.map_or(0, |i| (i + 1) % n) });
    }
}
