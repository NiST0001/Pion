use std::{collections::{HashMap, HashSet}, rc::Rc};

use super::{SidebarView, SessionKey, tree::Session};

/// Imported favorites have a path only. Explicit changes belong to a
/// worktree, including a removal of an imported favorite.
#[derive(Clone, Default)]
pub(crate) struct FavoritePaths {
    pub imported: HashSet<String>,
    pub overrides: HashMap<String, HashMap<String, bool>>,
}

impl FavoritePaths {
    pub fn contains(&self, cwd: &str, path: &str) -> bool {
        self.overrides.get(cwd).and_then(|rows| rows.get(path)).copied()
            .unwrap_or_else(|| self.imported.contains(path))
    }

    pub(super) fn for_cwd(&self, cwd: &str) -> impl Iterator<Item = &String> {
        let rows = self.overrides.get(cwd);
        self.imported.iter().filter(move |path| !rows.is_some_and(|r| r.contains_key(*path)))
            .chain(rows.into_iter().flatten().filter_map(|(path, on)| on.then_some(path)))
    }
}

#[derive(Clone, Default)]
pub(crate) struct FavoritesProjection {
    pub paths: Rc<FavoritePaths>,
    pub status: FavoriteStatus,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum FavoriteStatus {
    #[default]
    Loading,
    Ready,
    Saving,
    Failed,
    Unavailable,
}

#[derive(Default)]
pub(super) struct BackendFavoritesView {
    projection: FavoritesProjection,
    reload_requested: bool,
}

impl SidebarView {
    pub(crate) fn project_favorites(&mut self, projection: FavoritesProjection) -> bool {
        let previous = &self.backend_favorites.projection;
        if Rc::ptr_eq(&previous.paths, &projection.paths) && previous.status == projection.status { return false; }
        self.backend_favorites.projection = projection;
        true
    }

    pub(crate) fn take_favorite_reload(&mut self) -> bool {
        std::mem::take(&mut self.backend_favorites.reload_requested) && self.tree.is_backend()
    }

    pub(super) fn favorite_status(&self) -> FavoriteStatus { self.backend_favorites.projection.status }

    pub(super) fn favorite_sessions(&self) -> Vec<&Session> {
        if self.tree.is_backend() {
            self.tree.indexed_favorites(&self.backend_favorites.projection.paths)
        } else {
            self.tree.sessions().into_iter().filter(|s| self.tree.is_favorite(&s.key)).collect()
        }
    }

    pub(super) fn is_project_favorite(&self, key: &SessionKey) -> bool {
        let SessionKey::Backend { project, .. } = key else { return self.tree.is_favorite(key); };
        self.tree.display_path(key).is_some_and(|path| self.backend_favorites.projection.paths.contains(project, path))
    }

    pub(super) fn favorite_visible(&self, key: &SessionKey) -> bool {
        self.project.favorites_open && !self.tree.is_archived(key) && self.is_project_favorite(key)
            && self.tree.session(key).is_some_and(|s| s.matches(&self.project.query))
    }

    pub(super) fn reload_favorites(&mut self) {
        if self.tree.is_backend() && self.favorite_status() == FavoriteStatus::Failed {
            self.backend_favorites.reload_requested = true;
        }
    }
}
