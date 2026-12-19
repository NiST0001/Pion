//! Session discovery and organizer data shared by the sidebar, archive and session actions.
use super::{BusinessScope, ConversationTarget, SAFE, archive_browser, is_absolute, text};
use crate::sidebar::organizer::{OrganizerFolder, OrganizerLayout, OrganizerPlacement};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const MUTATIONS: [&str; 6] = ["copy", "fork", "revert", "rename", "delete", "migrate"];

pub(super) struct Session {
    pub(super) path: String,
    pub(super) title: String,
    pub(super) folder: Option<String>,
    pub(super) archive_folder: Option<String>,
    pub(super) archived: bool,
    pub(super) identity: Option<String>,
    pub(super) temporary: bool,
    pub(super) deleting: bool,
    pub(super) discovered: bool,
}

impl Session {
    pub(super) fn restore_change(&self, cwd: &str) -> Value {
        json!({"type":"setSession","cwd":cwd,"path":self.path,"archived":false})
    }
}

pub(super) struct Snapshot {
    pub(super) cwd: String,
    pub(super) revision: u64,
    pub(super) sessions: Vec<Session>,
    pub(super) by_path: BTreeMap<String, usize>,
    pub(super) mutations: BTreeSet<String>,
    pub(super) destinations: Vec<(String, String)>,
    pub(super) organizer: OrganizerProjection,
    pub(super) archive_folders: BTreeMap<String, OrganizerFolder>,
    pub(super) archive: std::cell::RefCell<Option<archive_browser::Rows>>,
}

/// Display-only publication for Root/sidebar. Keep the discovery list intact for
/// guards, running sessions, queued items, favorites and normal selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrganizerProjection {
    pub epoch: u64, pub cwd: String, pub revision: u64, pub archived_paths: BTreeSet<String>,
    pub(crate) layout: OrganizerLayout,
}

impl OrganizerProjection {
    pub(crate) fn from_sidebar_reply(value: &Value, cwd: &str, epoch: u64) -> Option<Self> {
        Some(Snapshot::parse_for_owner(value, cwd, epoch)?.organizer)
    }
}

fn optional_text(value: &Value, key: &str) -> Option<Option<String>> {
    if value.get(key).is_none() { Some(None) } else { Some(Some(text(&value[key])?)) }
}
fn optional_order(value: &Value) -> Option<Option<u64>> {
    if value.get("order").is_none() { Some(None) } else { Some(Some(value["order"].as_u64().filter(|n| *n <= SAFE)?)) }
}
fn optional_bool(value: &Value, key: &str) -> Option<bool> {
    if value.get(key).is_none() { Some(false) } else { value[key].as_bool() }
}

impl Snapshot {
    #[cfg(test)]
    pub(super) fn parse(value: &Value, cwd: &str) -> Option<Self> { Self::parse_for_owner(value, cwd, 0) }

    pub(super) fn parse_for_owner(value: &Value, cwd: &str, epoch: u64) -> Option<Self> {
        if value["cwd"].as_str()? != cwd || value["organization"]["version"] != 1 { return None; }
        let unsupported = value["unsupported"].as_array()?;
        let mut mutations = BTreeSet::new();
        if let Some(values) = value.get("mutations") {
            for op in values.as_array()? {
                let op = op.as_str()?;
                if !MUTATIONS.contains(&op) || !mutations.insert(op.to_owned()) { return None; }
            }
        }
        let expected: Vec<_> = MUTATIONS.into_iter().filter(|op| !mutations.contains(*op)).map(|op| json!(op)).collect();
        if unsupported != &expected { return None; }
        let organization = &value["organization"];
        let revision = organization["revision"].as_u64().filter(|n| *n <= SAFE)?;
        let mut ids = BTreeMap::new(); let mut folders = Vec::new();
        for f in organization["folders"].as_array()? {
            let id = text(&f["id"])?;
            if f["cwd"].as_str()? != cwd || ids.insert(id.clone(), optional_bool(f, "archiveOnly")?).is_some() { return None; }
            folders.push(OrganizerFolder { id, name: text(&f["name"])?, parent: optional_text(f, "parentId")?,
                collapsed: optional_bool(f, "collapsed")?, order: optional_order(f)? });
        }
        let by_id: BTreeMap<_, _> = folders.iter().map(|f| (f.id.as_str(), f)).collect();
        let mut checked = BTreeSet::new();
        for f in &folders {
            let mut visiting = BTreeSet::new(); let mut current = Some(f.id.as_str());
            while let Some(id) = current {
                if checked.contains(id) { break; }
                if !visiting.insert(id) { return None; }
                current = by_id.get(id)?.parent.as_deref();
                if current.is_some_and(|parent| ids.get(parent) != ids.get(id)) { return None; }
            }
            checked.extend(visiting);
        }
        let (folders, archived): (Vec<_>, Vec<_>) = folders.into_iter().partition(|f| !ids[&f.id]);
        let archive_folders: BTreeMap<_, _> = archived.into_iter().map(|f| (f.id.clone(), f)).collect();
        let mut placements = BTreeMap::new();
        for p in organization["sessions"].as_array()? {
            let path = text(&p["path"])?;
            if p["cwd"].as_str()? != cwd || placements.insert(path, p).is_some() { return None; }
            if optional_text(p, "folderId")?.is_some_and(|id| ids.get(&id) != Some(&false)) { return None; }
            if optional_text(p, "archiveFolderId")?.is_some_and(|id| p["archived"] != true || !archive_folders.contains_key(&id)) { return None; }
            optional_bool(p, "archived")?; optional_order(p)?;
            if p.get("title").is_some() && !p["title"].is_string() { return None; }
        }
        let mut by_path = BTreeMap::new(); let mut sessions = Vec::new();
        let absent = Value::Null;
        for s in value["sessions"].as_array()? {
            let path = text(&s["path"])?;
            if s["cwd"].as_str()? != cwd || by_path.insert(path.clone(), sessions.len()).is_some() { return None; }
            let p = placements.get(&path).copied().unwrap_or(&absent);
            let title = p["title"].as_str().or_else(|| s["title"].as_str()).unwrap_or(&path).to_owned();
            sessions.push(Session { path, title, folder: optional_text(p, "folderId")?, archive_folder: optional_text(p, "archiveFolderId")?, archived: optional_bool(p, "archived")?,
                identity: optional_text(s, "id")?.or(optional_text(s, "sessionId")?), temporary: optional_bool(s, "temporary")?, deleting: optional_bool(s, "deleting")?, discovered: true });
        }
        let mut organizer = OrganizerProjection { epoch, cwd: cwd.into(), revision, archived_paths: BTreeSet::new(),
            layout: OrganizerLayout { folders, placements: BTreeMap::new() } };
        for (path, p) in placements {
            if p["archived"] == true { organizer.archived_paths.insert(path.clone()); }
            organizer.layout.placements.insert(path.clone(), OrganizerPlacement {
                folder: optional_text(p, "folderId")?, order: optional_order(p)?,
            });
            if !by_path.contains_key(&path) && p["archived"] == true {
                by_path.insert(path.clone(), sessions.len());
                sessions.push(Session { title: p["title"].as_str().unwrap_or(&path).to_owned(), path,
                    folder: optional_text(p, "folderId")?, archive_folder: optional_text(p, "archiveFolderId")?, archived: true,
                    identity: None, temporary: false, deleting: false, discovered: false });
            }
        }
        let mut destinations = Vec::new(); let mut destination_cwds = BTreeSet::new();
        if let Some(values) = value.get("destinations") {
            for row in values.as_array()? {
                let path = text(&row["cwd"])?;
                if !is_absolute(&path) || path == cwd || !destination_cwds.insert(path.clone()) { return None; }
                let title = row["title"].as_str().unwrap_or(&path).to_owned();
                destinations.push((path, title));
            }
        }
        Some(Self { cwd: cwd.into(), revision, sessions, by_path, mutations, destinations,
            organizer, archive_folders, archive: Default::default() })
    }

    pub(super) fn session(&self, path: &str) -> Option<&Session> { self.sessions.get(*self.by_path.get(path)?) }

    pub(super) fn source(&self, target: &ConversationTarget) -> Option<&Session> {
        let row = self.session(target.session_path.as_deref()?)?;
        (self.cwd == target.cwd && row.identity.is_some() && row.identity == target.session_id
            && row.discovered && !row.temporary && !row.deleting).then_some(row)
    }
    fn supports_source(&self, operation: &str, target: &ConversationTarget) -> bool {
        self.mutations.contains(operation) && self.source(target).is_some()
    }
    pub(super) fn clone_source(&self, target: &ConversationTarget) -> bool { self.supports_source("copy", target) }
}

/// Offer registered destinations only for the selected saved session.
pub(crate) fn migration_destinations(value: &Value, scope: &BusinessScope) -> Option<Vec<(String, String)>> {
    let target = scope.target.as_ref()?;
    let snapshot = Snapshot::parse_for_owner(value, &target.cwd, scope.epoch)?;
    snapshot.supports_source("migrate", target).then_some(snapshot.destinations)
}

#[derive(Clone)]
pub(super) struct ForkPoints {
    pub(super) points: Vec<(String, String)>,
    pub(super) leaf: Option<String>,
}

impl ForkPoints {
    pub(super) fn parse(value: &Value) -> Option<Self> {
        let leaf = if value["leafId"].is_null() { None } else { Some(text(&value["leafId"])?) };
        let mut ids = BTreeSet::new(); let mut points = Vec::new();
        for point in value["points"].as_array()? {
            let id = text(&point["entryId"])?;
            if !ids.insert(id.clone()) { return None; }
            points.push((id, point["preview"].as_str()?.to_owned()));
        }
        Some(Self { points, leaf })
    }
}
