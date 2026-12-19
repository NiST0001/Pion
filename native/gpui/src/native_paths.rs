//! Lexical native path identity; no filesystem access or symlink resolution.

use std::path::{Component, Path, PathBuf, MAIN_SEPARATOR_STR};

pub fn is_absolute(path: &str) -> bool {
    !path.contains('\0') && Path::new(path).is_absolute()
}

/// Match Node's absolute lexical cwd identity without resolving symlink aliases.
pub fn normalize_cwd(cwd: &str) -> Option<String> {
    if !is_absolute(cwd) { return None; }
    let mut normalized = PathBuf::new();
    for part in Path::new(cwd).components() {
        match part {
            Component::RootDir | Component::Normal(_) => normalized.push(part.as_os_str()),
            Component::CurDir => {}, Component::ParentDir => { normalized.pop(); },
            // Keep drive case and the UNC server/share; Node uses native separators.
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str().to_str()?.replace('/', MAIN_SEPARATOR_STR)),
        }
    }
    normalized.to_str().map(str::to_owned)
}

pub fn valid_cwd(cwd: &str) -> bool { normalize_cwd(cwd).as_deref() == Some(cwd) }

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn windows_cwd_keeps_the_drive_or_share_root() {
        for (input, expected) in [
            ("d:/fixture/./alias/../项目/", r"d:\fixture\项目"),
            (r"C:\..\..", r"C:\"),
            (r"\\server\share", r"\\server\share\"),
            ("//server/share/../work/", r"\\server\share\work"),
            (r"\\server\share\alias\..\..", r"\\server\share\"),
        ] {
            assert_eq!(normalize_cwd(input).as_deref(), Some(expected));
            assert!(valid_cwd(expected));
        }
        for invalid in ["/", r"\work", "C:relative", "C:/bad\0cwd", r"\\server"] {
            assert!(normalize_cwd(invalid).is_none());
        }
        assert!(!valid_cwd("C:/work"));
    }

    #[cfg(unix)]
    #[test]
    fn absolute_cwd_is_lexical_and_preserves_alias_names() {
        assert_eq!(normalize_cwd("/fixture/./alias/../work/"), Some("/fixture/work".into()));
        assert_eq!(normalize_cwd("/../../"), Some("/".into()));
        assert!(normalize_cwd("relative").is_none());
        assert!(normalize_cwd("/bad\0cwd").is_none());
        assert!(valid_cwd(&format!("/{}work", "dir/".repeat(1024))));
        assert!(valid_cwd("/fixture/alias"));
        assert!(!valid_cwd("/fixture/./alias"));
    }
}
