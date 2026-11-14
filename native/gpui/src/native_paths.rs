//! Lexical native path identity; no filesystem access or symlink resolution.

/// Match Node's absolute lexical cwd identity without resolving symlink aliases.
pub fn normalize_cwd(cwd: &str) -> Option<String> {
    use std::path::{Component, Path, PathBuf};
    if cwd.contains('\0') || cwd.encode_utf16().count() > 4096 || !Path::new(cwd).is_absolute() { return None; }
    let mut normalized = PathBuf::new();
    for part in Path::new(cwd).components() {
        match part {
            Component::RootDir | Component::Normal(_) => normalized.push(part.as_os_str()),
            Component::CurDir => {}, Component::ParentDir => { normalized.pop(); },
            Component::Prefix(_) => return None,
        }
    }
    normalized.to_str().map(str::to_owned)
}

pub fn valid_cwd(cwd: &str) -> bool { normalize_cwd(cwd).as_deref() == Some(cwd) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_cwd_is_lexical_and_preserves_alias_names() {
        assert_eq!(normalize_cwd("/fixture/./alias/../work/"), Some("/fixture/work".into()));
        assert_eq!(normalize_cwd("/../../"), Some("/".into()));
        assert!(normalize_cwd("relative").is_none());
        assert!(normalize_cwd("/bad\0cwd").is_none());
        assert!(normalize_cwd(&format!("/{}", "a".repeat(4096))).is_none());
        assert!(valid_cwd("/fixture/alias"));
        assert!(!valid_cwd("/fixture/./alias"));
    }
}
