//! Favorites on the current workspace's existing profile connection.
use std::{cell::Cell, collections::HashSet, path::Path, rc::Rc};
use serde_json::{Value, json};
use pion_native_dev::{agent_wire::{AgentMethod as Method, AgentMode}, read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner}};
use crate::sidebar::favorites::{FavoriteIntent, FavoriteStatus as Status, FavoritesProjection};

#[derive(Default)]
pub(crate) struct Favorites {
    view: FavoritesProjection,
    flight: Option<(u64, Method, Step)>,
}

enum Step {
    Read,
    Snapshot,
    Page { id: String, total: usize, paths: HashSet<String> },
    Set(Value),
}

impl Favorites {
    pub fn project(&self) -> FavoritesProjection { self.view.clone() }

    pub fn sync(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>, cwd: &str, intent: Option<FavoriteIntent>) {
        if self.view.cwd != cwd {
            self.view = FavoritesProjection { cwd: cwd.into(), ..Default::default() };
            self.flight = None;
        }
        if owner.state() != OwnerState::Ready {
            self.view.writable_snapshot = None;
            if matches!(owner.state(), OwnerState::Closed | OwnerState::Failed | OwnerState::Closing) {
                self.view.status = Status::Unavailable;
                self.flight = None;
            }
            return;
        }
        if self.flight.is_some() { return; }
        match intent {
            Some(FavoriteIntent::Set { cwd: scope, path, snapshot, favorite, .. }) if scope == cwd && valid_path(&path)
                && owner.mode() == AgentMode::Interactive && self.view.writable_snapshot.as_ref() == Some(&snapshot)
                && self.view.status == Status::Ready && self.view.paths.contains(&path) != favorite => {
                let params = json!({"cwd": scope, "sessionPath": path, "snapshotId": snapshot, "favorite": favorite});
                self.view.writable_snapshot = None;
                self.view.status = Status::Saving;
                self.submit(owner, tickets, Method::DisplayFavoriteSet, params.clone(), Step::Set(params));
            }
            Some(FavoriteIntent::Reload) if self.view.status == Status::Failed => self.load(owner, tickets),
            _ if self.view.status == Status::Loading => self.load(owner, tickets),
            _ => {},
        }
    }

    fn load(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>) {
        self.view.writable_snapshot = None;
        self.view.status = Status::Loading;
        self.submit(owner, tickets, Method::DisplayRead, json!({}), Step::Read);
    }

    fn fail(&mut self) {
        self.view.status = Status::Failed;
        self.view.writable_snapshot = None;
    }

    fn submit(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>, method: Method, params: Value, step: Step) {
        let Some(ticket) = tickets.get().checked_add(1) else { self.fail(); return; };
        tickets.set(ticket);
        if owner.request(method, params, ticket).is_err() { self.fail(); }
        else { self.flight = Some((ticket, method, step)); }
    }

    pub fn event(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>, event: &OwnerEvent) {
        let Some((ticket, method, _)) = self.flight.as_ref() else { return; };
        let result = match event {
            OwnerEvent::Response(r) if r.ticket == *ticket && r.method == *method
                && r.connection_epoch == owner.connection_epoch() => r.result.as_ref().ok(),
            OwnerEvent::Rejected { ticket: rejected } if rejected == ticket => None,
            _ => return,
        };
        let (_, _, step) = self.flight.take().unwrap();
        if result.is_none_or(|v| self.accept(owner, tickets, step, v).is_none()) { self.fail(); }
    }

    fn accept(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>, step: Step, value: &Value) -> Option<()> {
        let cwd = self.view.cwd.as_str();
        match step {
            Step::Read => {
                if value["version"] != 1 || !matches!(value["state"].as_str(), Some("ready" | "absent")) { return None; }
                self.submit(owner, tickets, Method::DisplayCollections, json!({"kind":"favorite-snapshot", "cwd":cwd}), Step::Snapshot);
            }
            Step::Snapshot => {
                if !schema(value, 5, "favorite-snapshot", cwd) { return None; }
                let id = value["snapshotId"].as_str().filter(|id| id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))?;
                let total = usize::try_from(value["total"].as_u64()?).ok().filter(|n| *n <= 12 * 1024 * 1024 / 4)?;
                self.next(owner, tickets, id.into(), total, HashSet::new());
            }
            Step::Page { id, total, mut paths } => {
                if !schema(value, 8, "favorite-paths", cwd) || value["snapshotId"].as_str() != Some(id.as_str())
                    || value["total"].as_u64() != Some(total as u64) || value["offset"].as_u64() != Some(paths.len() as u64)
                    || serde_json::to_vec(value).ok()?.len() > 32 * 1024 { return None; }
                let items = value["items"].as_array().filter(|items| !items.is_empty() && items.len() <= 64 && paths.len() + items.len() <= total)?;
                for item in items { if !paths.insert(item.as_str().filter(|p| valid_path(p))?.to_owned()) { return None; } }
                if if paths.len() == total { value.get("nextOffset") != Some(&Value::Null) }
                    else { value["nextOffset"].as_u64() != Some(paths.len() as u64) } { return None; }
                self.next(owner, tickets, id, total, paths);
            }
            Step::Set(mut expected) => {
                expected["version"] = json!(1);
                if *value != expected { return None; }
                let path = value["sessionPath"].as_str()?;
                if value["favorite"].as_bool()? { Rc::make_mut(&mut self.view.paths).insert(path.into()); }
                else { Rc::make_mut(&mut self.view.paths).remove(path); }
                self.load(owner, tickets);
            }
        }
        Some(())
    }

    fn next(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>, id: String, total: usize, paths: HashSet<String>) {
        if paths.len() == total {
            self.view.paths = Rc::new(paths);
            self.view.writable_snapshot = (owner.mode() == AgentMode::Interactive).then_some(id);
            self.view.status = Status::Ready;
        } else {
            let params = json!({"kind":"favorite-paths", "cwd":self.view.cwd, "snapshotId":id, "offset":paths.len(), "limit":64});
            self.submit(owner, tickets, Method::DisplayCollections, params, Step::Page { id, total, paths });
        }
    }
}

fn schema(value: &Value, fields: usize, kind: &str, cwd: &str) -> bool {
    value.as_object().is_some_and(|o| o.len() == fields) && value["version"] == 1 && value["kind"] == kind && value["cwd"] == cwd
}

pub(crate) fn valid_path(path: &str) -> bool {
    Path::new(path).is_absolute() && path.encode_utf16().count() <= 4096 && !path.chars().any(|c| c < '\u{20}')
}
