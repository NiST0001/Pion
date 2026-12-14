use std::{collections::{HashMap, HashSet}, rc::Rc};

use super::{SidebarView, SessionKey};

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct FavoritesProjection {
    pub cwd: String,
    pub paths: Rc<HashSet<String>>,
    pub writable_snapshot: Option<String>,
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

pub(crate) enum FavoriteIntent {
    Reload,
    Set { cwd: String, path: String, snapshot: String, favorite: bool },
}

#[derive(Default)]
pub(super) struct BackendFavoritesView {
    projection: FavoritesProjection,
    targets: HashMap<String, String>,
    reload_requested: bool,
}

impl SidebarView {
    pub(crate) fn project_favorites(&mut self, projection: FavoritesProjection,
        targets: impl IntoIterator<Item = (String, String)>) -> bool {
        if self.tree.backend_project() != Some(projection.cwd.as_str()) { return false; }
        let targets = targets.into_iter().collect();
        let state = &mut self.backend_favorites;
        if state.projection == projection && state.targets == targets { return false; }
        state.projection = projection;
        state.targets = targets;
        true
    }

    pub(crate) fn take_favorite_intent(&mut self) -> Option<FavoriteIntent> {
        // Writes originate from the row menu; this list only retries a failed read.
        (std::mem::take(&mut self.backend_favorites.reload_requested) && self.tree.is_backend())
            .then_some(FavoriteIntent::Reload)
    }

    pub(super) fn favorite_status(&self) -> FavoriteStatus { self.backend_favorites.projection.status }

    pub(super) fn has_project_favorites(&self) -> bool {
        !self.backend_favorites.projection.paths.is_empty()
    }

    pub(super) fn is_project_favorite(&self, key: &SessionKey) -> bool {
        if !self.tree.is_backend() { return self.tree.is_favorite(key); }
        self.favorite_path(key).is_some_and(|path| self.backend_favorites.projection.paths.contains(path))
    }

    pub(super) fn favorite_visible(&self, key: &SessionKey) -> bool {
        self.project.favorites_open && !self.tree.is_archived(key) && self.is_project_favorite(key)
            && self.tree.session(key).is_some_and(|s| s.matches(&self.project.query))
    }

    fn favorite_path(&self, key: &SessionKey) -> Option<&str> {
        let SessionKey::Backend { project, route } = key else { return None; };
        let state = &self.backend_favorites;
        if self.tree.backend_project() != Some(project.as_ref()) || state.projection.cwd != project.as_ref() { return None; }
        state.targets.get(route.as_ref()).map(String::as_str)
    }

    pub(super) fn can_star(&self, key: &SessionKey) -> bool {
        !self.backend_favorites.reload_requested && self.backend_favorites.projection.writable_snapshot.is_some()
            && self.favorite_path(key).is_some()
    }

    pub(super) fn reload_favorites(&mut self) {
        if self.tree.is_backend() && self.favorite_status() == FavoriteStatus::Failed {
            self.backend_favorites.reload_requested = true;
        }
    }
}
