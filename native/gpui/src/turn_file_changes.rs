//! Display-only edit/write records from source-verified transcript data.
use std::{collections::BTreeMap, sync::Arc};

use serde_json::Value;

use crate::chat_state::{Entry, EntryId, Role};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileChangeKind { Edit, Write }
impl FileChangeKind {
    fn parse(name: &str) -> Option<Self> {
        match name { "edit" => Some(Self::Edit), "write" => Some(Self::Write), _ => None }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapturedFileChange {
    pub call_id: String,
    pub kind: FileChangeKind,
    /// Pi display diff for edits; captured input lines for writes. `None`
    /// distinguishes a completely omitted preview from a known empty write.
    pub preview: Option<Arc<str>>,
    pub partial: bool,
    /// Whole display lines omitted from the preview (possibly the entire preview).
    pub omitted_lines: usize,
    pub additions: usize,
    pub deletions: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: String,
    pub operations: Vec<CapturedFileChange>,
    pub additions: Option<usize>,
    pub deletions: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnFileChanges {
    pub user_key: u64,
    pub tail_key: u64,
    pub files: Vec<ChangedFile>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileChangeReceipt {
    user_entry_id: String,
    path: String,
    operation: CapturedFileChange,
}

fn sdk_id(value: &Value) -> Option<&str> {
    value.as_str().filter(|id| !id.is_empty() && !id.contains('\0'))
}

fn text_path(path: &str) -> bool {
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
    let suffix = name.rsplit_once('.').map(|(_, suffix)| suffix.to_ascii_lowercase());
    !matches!(suffix.as_deref(), Some(
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "svg" | "avif" | "heic" | "heif" | "tif" | "tiff" | "psd" | "exr" | "raw"
        | "mp4" | "webm" | "mov" | "mkv" | "avi" | "m4v" | "mpeg" | "mpg" | "wmv" | "flv" | "3gp"
        | "mp3" | "wav" | "ogg" | "flac" | "aac" | "m4a" | "aiff" | "opus" | "mid" | "midi"
        | "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "ods" | "odp"
        | "zip" | "gz" | "tgz" | "bz2" | "xz" | "7z" | "rar" | "tar" | "zst"
        | "exe" | "dll" | "so" | "dylib" | "bin" | "wasm" | "o" | "obj" | "a" | "lib" | "class" | "jar"
        | "woff" | "woff2" | "ttf" | "otf" | "eot" | "db" | "sqlite" | "sqlite3" | "blend" | "fbx" | "glb"))
}

/// The envelope has already passed its history owner checks. `isError`
/// is positive evidence: a missing flag or a synthetic tool status is insufficient.
fn read_change(message: &Value) -> Option<FileChangeReceipt> {
    if message["isError"].as_bool() != Some(false) { return None; }
    let change = &message["_pionFileChange"];
    if change["version"].as_u64() != Some(1) { return None; }
    let call_id = sdk_id(&message["toolCallId"])?;
    let user = sdk_id(&change["userEntryId"])?;
    let path = change["path"].as_str().filter(|path| !path.trim().is_empty()
        && !path.chars().any(char::is_control) && text_path(path))?;
    let kind = FileChangeKind::parse(change["kind"].as_str()?)?;
    let count = |key: &str| usize::try_from(change[key].as_u64().filter(|n| *n <= crate::agent_wire::SAFE_INTEGER)?).ok();
    let additions = count("additions")?;
    let deletions = count("deletions")?;
    let omitted_lines = count("omittedLines")?;
    let diff = change["diff"].as_str().filter(|diff| !diff.contains('\0'))?;
    if change["binary"].as_bool() == Some(true) { return None; }
    let preview: Arc<str> = match kind {
        FileChangeKind::Write => {
            let mut body = String::new();
            let mut shown = 0usize;
            if !diff.is_empty() {
                for line in diff.split('\n') {
                    shown += 1;
                    let (prefix, text) = line.strip_prefix('+')?.split_once(' ')?;
                    if prefix.parse::<usize>().ok() != Some(shown) { return None; }
                    if shown > 1 { body.push('\n'); }
                    body.push_str(text);
                }
            }
            if deletions != 0 || shown.checked_add(omitted_lines) != Some(additions) { return None; }
            Arc::from(body)
        }
        FileChangeKind::Edit => {
            if diff.is_empty() && omitted_lines == 0 { return None; }
            Arc::from(diff)
        }
    };
    Some(FileChangeReceipt {
        user_entry_id: user.into(), path: path.into(),
        operation: CapturedFileChange { call_id: call_id.into(), kind,
            preview: (!diff.is_empty() || omitted_lines == 0).then_some(preview),
            partial: omitted_lines != 0, omitted_lines, additions, deletions },
    })
}

/// Use physical branch slots in their accepted order. Both ends of the call
/// must be loaded under the same real user; duplicates poison that call ID.
fn history_file_changes<'a>(entries: impl Iterator<Item = &'a Value>) -> Vec<FileChangeReceipt> {
    let mut calls = BTreeMap::new();
    let mut results = BTreeMap::new();
    let mut user = None;
    let mut group = 0usize;
    for (position, entry) in entries.enumerate() {
        if matches!(entry["type"].as_str(), Some("compaction" | "branch_summary")) { group += 1; }
        if entry["type"] != "message" { continue; }
        let message = &entry["message"];
        let entry_id = sdk_id(&entry["id"]);
        match message["role"].as_str() {
            Some("user") => user = entry_id,
            Some("assistant") => {
                group += 1;
                for (block, part) in message["content"].as_array().into_iter().flatten().enumerate() {
                    if part["type"] != "toolCall" { continue; }
                    if let Some(call) = sdk_id(&part["id"]) {
                        let record = user.zip(entry_id).map(|(user, id)| (position, block, group, user, id, &part["name"]));
                        calls.entry(call).and_modify(|previous| *previous = None).or_insert(record);
                    }
                }
            }
            Some("toolResult") => {
                if let Some(call) = sdk_id(&message["toolCallId"]) {
                    let record = user.zip(entry_id).map(|(user, id)| (position, group, user, id, message));
                    results.entry(call).and_modify(|previous| *previous = None).or_insert(record);
                }
            }
            // An opaque message slot may hide a real boundary.
            None => user = None,
            _ => {}
        }
    }
    let mut ordered = Vec::new();
    for (id, call) in calls {
        let Some((call_pos, block, call_group, user, _, name)) = call else { continue; };
        let Some(Some((result_pos, result_group, result_user, _, message))) = results.get(id) else { continue; };
        if call_pos >= *result_pos || call_group != *result_group || user != *result_user { continue; }
        if let Some(change) = read_change(message).filter(|change|
            change.user_entry_id == user && name.as_str().and_then(FileChangeKind::parse) == Some(change.operation.kind)) {
            ordered.push(((call_pos, block), change));
        }
    }
    ordered.sort_unstable_by_key(|(order, _)| *order);
    ordered.into_iter().map(|(_, change)| change).collect()
}

#[derive(Clone, Debug)]
pub struct HistoryTurnFileChanges {
    pub user: EntryId,
    pub tail: EntryId,
    /// Only a later real user in the same accepted window closes an interior turn.
    pub closed_by_user: bool,
    pub files: Vec<ChangedFile>,
}

pub(crate) fn project_history_turns<'a>(raw: impl Iterator<Item = &'a Value> + Clone, rows: &[Entry], complete_tail: bool) -> Vec<HistoryTurnFileChanges> {
    project_history_turn_refs(raw, rows.iter(), complete_tail)
}

pub(crate) fn project_history_turn_refs<'a, 'b>(raw: impl Iterator<Item = &'a Value> + Clone,
    rows: impl Iterator<Item = &'b Entry>, complete_tail: bool) -> Vec<HistoryTurnFileChanges> {
    let captures = history_file_changes(raw.clone());
    let mut by_user = BTreeMap::<&str, Vec<_>>::new();
    for change in &captures { by_user.entry(&change.user_entry_id).or_default().push(change); }
    let visible: BTreeMap<_, _> = rows.filter_map(|row| match &row.id {
        EntryId::Sdk(id) => Some((id.as_str(), row)),
        _ => None,
    }).collect();
    let mut current: Option<(&Entry, &Entry)> = None;
    let mut turns = Vec::new();
    let mut finish = |(user, tail): (&Entry, &Entry), closed_by_user| {
        let EntryId::Sdk(id) = &user.id else { return; };
        if let Some(changes) = by_user.remove(id.as_str()) {
            turns.push(HistoryTurnFileChanges { user: user.id.clone(), tail: tail.id.clone(), closed_by_user,
                files: group_file_changes(changes) });
        }
    };
    for entry in raw {
        if entry["type"] != "message" { continue; }
        let visible_row = sdk_id(&entry["id"]).and_then(|id| visible.get(id).copied());
        match entry["message"]["role"].as_str() {
            Some("user") => {
                if let Some(prior) = current.take() { finish(prior, true); }
                current = visible_row.filter(|row| row.role == Role::User).map(|row| (row, row));
            }
            Some("assistant") => {
                if let Some((_, tail)) = &mut current
                    && let Some(row) = visible_row.filter(|row| row.role == Role::Assistant) { *tail = row; }
            }
            // The producer can make an unsupported user message opaque; it is
            // unsafe to close at this slot or carrying on across it.
            None => current = None,
            _ => {}
        }
    }
    if complete_tail && let Some(current) = current { finish(current, false); }
    turns
}

fn group_file_changes<'a>(changes: impl IntoIterator<Item = &'a FileChangeReceipt>) -> Vec<ChangedFile> {
    let mut slots = BTreeMap::new();
    let mut files: Vec<ChangedFile> = Vec::new();
    for change in changes {
        let index = *slots.entry(change.path.as_str()).or_insert(files.len());
        if index == files.len() {
            files.push(ChangedFile { path: change.path.clone(), operations: Vec::new(), additions: Some(0), deletions: Some(0) });
        }
        let file = &mut files[index];
        let operation = &change.operation;
        file.additions = file.additions.and_then(|a| a.checked_add(operation.additions));
        file.deletions = file.deletions.and_then(|a| a.checked_add(operation.deletions));
        file.operations.push(operation.clone());
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> Vec<Value> {
        let result = |id: &str, call: &str, path: &str, kind: &str, diff: &str, omitted| json!({
            "type":"message", "id":id, "message":{
                "role":"toolResult", "toolCallId":call, "isError":false,
                "_pionFileChange":{"version":1,"userEntryId":"u","path":path,"kind":kind,
                    "additions":1,"deletions":0,"diff":diff,"omittedLines":omitted}
            }
        });
        vec![
            json!({"type":"message","id":"u","message":{"role":"user"}}),
            json!({"type":"message","id":"a","message":{"role":"assistant","content":[
                {"type":"toolCall","id":"w","name":"write"},
                {"type":"toolCall","id":"other","name":"edit"},
                {"type":"toolCall","id":"e","name":"edit"}
            ]}}),
            result("r1", "e", "a.txt", "edit", "", 1),
            result("r2", "other", "b.txt", "edit", "+1 other", 0),
            result("r3", "w", "a.txt", "write", "+1 first", 0),
        ]
    }

    #[test]
    fn complete_change_keeps_long_paths_ids_and_text() {
        let mut raw = fixture();
        let message = &mut raw[4]["message"];
        message["toolCallId"] = json!("c".repeat(513));
        message["_pionFileChange"]["path"] = json!(format!("{}file.txt", "dir/".repeat(120)));
        let body = "界 ".repeat(50_000);
        message["_pionFileChange"]["diff"] = json!(format!("+1 {body}"));
        let receipt = read_change(message).unwrap();
        assert_eq!(receipt.operation.preview.as_deref(), Some(body.as_str()));
    }

    #[test]
    fn tracks_call_order_and_independent_preview_loss() {
        let raw = fixture();
        let rows = [("u", Role::User), ("a", Role::Assistant)].map(|(id, role)| Entry {
            id: EntryId::Sdk(id.into()), role, text: String::new(), final_body: true, truncated: false,
        });
        assert!(project_history_turns(raw.iter(), &rows, false).is_empty());
        let turns = project_history_turns(raw.iter(), &rows, true);
        assert_eq!(turns.len(), 1);
        assert!(!turns[0].closed_by_user);
        let files = &turns[0].files;
        assert_eq!(files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["a.txt", "b.txt"]);
        let ops = &files[0].operations;
        assert_eq!(ops[0].preview.as_deref(), Some("first"));
        assert_eq!(ops[1].preview, None);
        assert!(ops[1].partial);
        assert_eq!(files[0].additions, Some(2));
    }

    #[test]
    fn rejects_orphan_cross_turn_duplicate_and_unconfirmed_results() {
        let mut raw = fixture();
        assert!(history_file_changes(raw[1..].iter()).is_empty());
        raw[2]["message"]["isError"] = Value::Null;
        let mut duplicate = raw[3].clone();
        duplicate["id"] = json!("duplicate");
        raw.push(duplicate);
        raw[4]["message"]["_pionFileChange"]["userEntryId"] = json!("off-branch");
        assert!(history_file_changes(raw.iter()).is_empty());
    }
}
