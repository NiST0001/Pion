//! Test-only asset source. The shared geometric mark is a Pion-authored placeholder,
//! with no intended icon meaning; product artwork requires a separate review.
use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

const PLACEHOLDER: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="7" fill="currentColor"/><rect x="10" y="5" width="4" height="14" fill="white"/></svg>"##;
const PATHS: [&str; 12] = [
    "icons/close.svg",
    "icons/dash.svg",
    "icons/github.svg",
    "icons/inspector.svg",
    "icons/resize-corner.svg",
    "icons/sort-ascending.svg",
    "icons/sort-descending.svg",
    "icons/star-fill.svg",
    "icons/window-close.svg",
    "icons/window-maximize.svg",
    "icons/window-minimize.svg",
    "icons/window-restore.svg",
];

struct ProbeAssets;

impl AssetSource for ProbeAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(PATHS.contains(&path).then_some(Cow::Borrowed(PLACEHOLDER)))
    }

    fn list(&self, prefix: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(PATHS.iter().filter(|path| path.starts_with(prefix)).map(|path| (*path).into()).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_component::{IconName, IconNamed};

    #[test]
    fn component_names_resolve_to_original_placeholders() {
        let _: fn(gpui::Application, ProbeAssets) -> gpui::Application =
            gpui::Application::with_assets;
        let source: &dyn AssetSource = &ProbeAssets;
        let names = [
            IconName::Close, IconName::Dash, IconName::Github, IconName::Inspector,
            IconName::ResizeCorner, IconName::SortAscending, IconName::SortDescending,
            IconName::StarFill, IconName::WindowClose, IconName::WindowMaximize,
            IconName::WindowMinimize, IconName::WindowRestore,
        ];
        for (name, expected) in names.into_iter().zip(PATHS) {
            let path = name.path();
            assert_eq!(path.as_ref(), expected);
            assert_eq!(source.load(path.as_ref()).unwrap().as_deref(), Some(PLACEHOLDER));
        }
    }

    #[test]
    fn unknown_paths_have_no_fallback_and_list_stays_in_whitelist() {
        let source = ProbeAssets;
        for path in ["", "icons/search.svg", "icons/Close.svg", "icons/../icons/close.svg", "/icons/close.svg", "icons/close.svg/extra"] {
            assert!(source.load(path).unwrap().is_none(), "{path}");
        }
        let all = source.list("").unwrap();
        assert_eq!(all.iter().map(|s| s.as_ref()).collect::<Vec<&str>>(), PATHS);
        let windows = source.list("icons/window-").unwrap();
        assert_eq!(windows.iter().map(|s| s.as_ref()).collect::<Vec<&str>>(), &PATHS[8..]);
        assert!(source.list("other/").unwrap().is_empty());
    }
}
