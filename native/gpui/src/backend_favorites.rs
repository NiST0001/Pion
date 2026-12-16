//! One profile-wide favorite read. Only writes select a worktree.
use std::{cell::Cell, collections::VecDeque, path::Path, rc::Rc};
use serde_json::{Value, json};
use pion_native_dev::{agent_wire::{AgentMethod as Method, AgentMode}, read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner}};
use crate::sidebar::favorites::{FavoritePaths, FavoriteStatus as Status, FavoritesProjection};

#[derive(Default)]
pub(crate) struct Favorites {
    view: FavoritesProjection,
    writable_snapshot: Option<String>,
    flight: Option<(u64, Method, Step)>,
    pending: VecDeque<(String, String, bool)>,
}

enum Step {
    Read,
    Snapshot,
    Page { id: String, total: usize, offset: usize, paths: FavoritePaths },
    Set(Value),
}

impl Favorites {
    pub fn project(&self) -> FavoritesProjection { self.view.clone() }

    pub fn sync(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>, reload: bool) {
        if owner.state() != OwnerState::Ready {
            self.writable_snapshot = None;
            if matches!(owner.state(), OwnerState::Closed | OwnerState::Failed | OwnerState::Closing) {
                self.view.status = Status::Unavailable;
                self.flight = None;
                self.pending.clear();
            }
            return;
        }
        if self.flight.is_none() && (self.view.status == Status::Loading || reload && self.view.status == Status::Failed) {
            self.load(owner, tickets);
        }
    }

    pub fn set(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>, cwd: &str, path: &str, favorite: bool) -> bool {
        // The previous ACK is visible before the next writable snapshot arrives.
        // Carry explicit clicks across that read, then compare with the fresh paths.
        if self.view.status == Status::Failed { self.load(owner, tickets); }
        if self.flight.is_some() {
            self.pending.push_back((cwd.into(), path.into(), favorite));
            return true;
        }
        if self.view.paths.contains(cwd, path) == favorite { return true; }
        let Some(snapshot) = self.writable_snapshot.take() else { return false; };
        let params = json!({"cwd":cwd, "sessionPath":path, "snapshotId":snapshot, "favorite":favorite});
        self.view.status = Status::Saving;
        self.submit(owner, tickets, Method::DisplayFavoriteSet, params.clone(), Step::Set(params));
        self.flight.is_some()
    }

    fn load(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>) {
        self.writable_snapshot = None;
        self.view.status = Status::Loading;
        self.submit(owner, tickets, Method::DisplayRead, json!({}), Step::Read);
    }

    fn fail(&mut self) {
        self.view.status = Status::Failed;
        self.writable_snapshot = None;
        self.pending.clear();
    }

    fn submit(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>, method: Method, params: Value, step: Step) {
        let Some(ticket) = tickets.get().checked_add(1) else { self.fail(); return; };
        tickets.set(ticket);
        if owner.request(method, params, ticket).is_err() { self.fail(); }
        else { self.flight = Some((ticket, method, step)); }
    }

    pub fn event(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>, event: &OwnerEvent) {
        // Layout, preference and project path writes retire the same display snapshot.
        if let OwnerEvent::Response(r) = event && r.connection_epoch == owner.connection_epoch()
            && self.view.status == Status::Ready && let Ok(value) = &r.result
            && (r.method == Method::DisplayLayoutSet
                || r.method == Method::ProjectRename && (value["saved"] == true || matches!(value["reason"].as_str(), Some("data" | "partial")))
                || r.method == Method::BusinessRequest
                && value["domain"] == "preferences" && value["operation"] == "display.set")
        {
            self.load(owner, tickets);
            return;
        }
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
        match step {
            Step::Read => {
                if value["version"] != 1 || !matches!(value["state"].as_str(), Some("ready" | "absent")) { return None; }
                self.submit(owner, tickets, Method::DisplayCollections, json!({"kind":"favorite-snapshot"}), Step::Snapshot);
            }
            Step::Snapshot => {
                if !schema(value, 4, "favorite-snapshot") { return None; }
                let id = value["snapshotId"].as_str().filter(|id| id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))?;
                let total = usize::try_from(value["total"].as_u64()?).ok()?;
                self.next(owner, tickets, id.into(), total, 0, FavoritePaths::default());
            }
            Step::Page { id, total, offset, mut paths } => {
                if !schema(value, 7, "favorite-paths") || value["snapshotId"].as_str() != Some(id.as_str())
                    || value["total"].as_u64() != Some(total as u64) || value["offset"].as_u64() != Some(offset as u64) { return None; }
                let items = value["items"].as_array().filter(|items| !items.is_empty() && items.len() <= 64 && offset + items.len() <= total)?;
                for item in items {
                    if let Some(path) = item.as_str() {
                        if !valid_path(path) || !paths.imported.insert(path.into()) { return None; }
                    } else {
                        let cwd = item["cwd"].as_str().filter(|p| valid_path(p))?;
                        let path = item["sessionPath"].as_str().filter(|p| valid_path(p))?;
                        let rows = paths.overrides.entry(cwd.into()).or_default();
                        if rows.insert(path.into(), item["favorite"].as_bool()?).is_some() { return None; }
                    }
                }
                let end = offset + items.len();
                if if end == total { value.get("nextOffset") != Some(&Value::Null) }
                    else { value["nextOffset"].as_u64() != Some(end as u64) } { return None; }
                self.next(owner, tickets, id, total, end, paths);
            }
            Step::Set(mut expected) => {
                expected["version"] = json!(1);
                if *value != expected { return None; }
                let cwd = value["cwd"].as_str()?;
                let path = value["sessionPath"].as_str()?;
                Rc::make_mut(&mut self.view.paths).overrides.entry(cwd.into()).or_default()
                    .insert(path.into(), value["favorite"].as_bool()?);
                self.load(owner, tickets);
            }
        }
        Some(())
    }

    fn next(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>, id: String, total: usize, offset: usize, paths: FavoritePaths) {
        if offset == total {
            self.view.paths = Rc::new(paths);
            self.writable_snapshot = (owner.mode() == AgentMode::Interactive).then_some(id);
            self.view.status = Status::Ready;
            while self.flight.is_none() && let Some((cwd, path, favorite)) = self.pending.pop_front() {
                if !self.set(owner, tickets, &cwd, &path, favorite) { break; }
            }
        } else {
            let params = json!({"kind":"favorite-paths", "snapshotId":id, "offset":offset, "limit":64});
            self.submit(owner, tickets, Method::DisplayCollections, params, Step::Page { id, total, offset, paths });
        }
    }
}

fn schema(value: &Value, fields: usize, kind: &str) -> bool {
    value.as_object().is_some_and(|o| o.len() == fields) && value["version"] == 1 && value["kind"] == kind
}

pub(crate) fn valid_path(path: &str) -> bool {
    Path::new(path).is_absolute() && !path.chars().any(|c| c < '\u{20}')
}
