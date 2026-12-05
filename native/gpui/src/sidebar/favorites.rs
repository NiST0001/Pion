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
    Set { route: String, cwd: String, path: String, session_id: String, snapshot: String, favorite: bool },
}

#[derive(Default)]
pub(super) struct BackendFavoritesView {
    projection: FavoritesProjection,
    targets: HashMap<String, String>,
    intent: Option<FavoriteIntent>,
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
        self.backend_favorites.intent.take().filter(|intent| match intent {
            FavoriteIntent::Reload => self.tree.is_backend(),
            FavoriteIntent::Set { route, cwd, path, session_id, snapshot, .. } => {
                let state = &self.backend_favorites;
                self.tree.backend_project() == Some(cwd.as_str())
                    && state.projection.writable_snapshot.as_ref() == Some(snapshot)
                    && state.targets.get(route) == Some(path)
                    && !self.tree.backend_path_archived(cwd, path)
                    && self.project.row_targets.get(route).is_some_and(|target| target.cwd == *cwd
                        && target.session_path.as_ref() == Some(path) && target.session_id.as_ref() == Some(session_id))
            }
        })
    }

    pub(super) fn favorite_status(&self) -> FavoriteStatus { self.backend_favorites.projection.status }

    pub(super) fn is_project_favorite(&self, key: &SessionKey) -> bool {
        if !self.tree.is_backend() { return self.tree.is_favorite(key); }
        self.favorite_path(key).is_some_and(|path| self.backend_favorites.projection.paths.contains(path))
    }

    fn favorite_path(&self, key: &SessionKey) -> Option<&str> {
        let SessionKey::Backend { project, route } = key else { return None; };
        let state = &self.backend_favorites;
        if self.tree.backend_project() != Some(project.as_ref()) || state.projection.cwd != project.as_ref() { return None; }
        state.targets.get(route.as_ref()).map(String::as_str)
    }

    pub(super) fn can_star(&self, key: &SessionKey) -> bool {
        self.backend_favorites.intent.is_none() && self.backend_favorites.projection.writable_snapshot.is_some()
            && self.favorite_path(key).is_some()
    }

    pub(super) fn activate_star(&mut self, key: &SessionKey, favorite: bool) {
        if self.tree.session(key).is_none() || self.tree.is_archived(key)
            || self.is_project_favorite(key) == favorite { return; }
        if !self.tree.is_backend() {
            self.tree.toggle_favorite(key);
        } else if self.can_star(key) && let SessionKey::Backend { project, route } = key {
            let Some(path) = self.favorite_path(key) else { return; };
            let Some(session_id) = self.project.row_targets.get(route.as_ref())
                .filter(|target| target.cwd == project.as_ref() && target.session_path.as_deref() == Some(path))
                .and_then(|target| target.session_id.clone()) else { return; };
            self.backend_favorites.intent = Some(FavoriteIntent::Set { route: route.to_string(), cwd: project.to_string(),
                path: path.to_owned(), session_id, snapshot: self.backend_favorites.projection.writable_snapshot.clone().unwrap(), favorite });
        }
    }

    pub(super) fn reload_favorites(&mut self) {
        if self.tree.is_backend() && self.favorite_status() == FavoriteStatus::Failed && self.backend_favorites.intent.is_none() {
            self.backend_favorites.intent = Some(FavoriteIntent::Reload);
        }
    }
}
