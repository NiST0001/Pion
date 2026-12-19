//! Explicit draft media operations on the parent's existing interactive owner.
//! The parent owns the picker token, current editor/IME and selection, and all
//! editor mutations. No filesystem, SDK, assets, worker, or owner pump here.

use std::{cell::Cell, collections::{HashMap, HashSet, VecDeque}, path::{Path, PathBuf}};

use pion_native_dev::private_preview::MediaPreview;

pub enum DraftPreview {
    Image(MediaPreview),
    Text { text: String, truncated: bool },
}
use pion_native_dev::private_preview::decode_thumbnail;
use pion_native_dev::{
    agent_wire::{AgentMethod as Method, AgentMode},
    conversation_state::DraftReceipt,
    draft_persistence::uuid_v4,
    native_paths::valid_cwd,
    read_only_owner::{OwnerEvent, ReadOnlyOwner},
};
use serde_json::{Value, json};

use crate::{backend_chat::Selection, draft_media::{DraftMedia, reference_path}};

use crate::agent_wire::SAFE_INTEGER as SAFE;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaContext {
    pub selection: Selection,
    pub draft: DraftReceipt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind { Attachment, Reference }

impl MediaKind {
    fn receipt_key(self) -> &'static str {
        match self { Self::Attachment => "attachment", Self::Reference => "reference" }
    }
    fn prepare(self) -> Method {
        match self { Self::Attachment => Method::AttachmentsPrepare, Self::Reference => Method::ReferencesPrepare }
    }
    fn release(self) -> Method {
        match self { Self::Attachment => Method::AttachmentsRelease, Self::Reference => Method::ReferencesRelease }
    }
    fn ids(self, draft: &DraftReceipt) -> &[String] {
        match self { Self::Attachment => &draft.attachment_ids, Self::Reference => &draft.reference_ids }
    }
    fn valid_id(self, id: &str) -> bool {
        id.strip_prefix(match self { Self::Attachment => "attachment-", Self::Reference => "reference-" })
            .is_some_and(uuid_v4)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaError {
    InvalidPath,
    DraftCapacity,
    NotSent(&'static str),
    HostRejected,
    InvalidReceipt,
    OwnerUnavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReleaseOutcome {
    Released,
    NotSent(MediaError),
    /// The host can mutate before its final selection/writer guard. An error
    /// reply or unusable ACK does not prove the item still exists.
    Unknown(MediaError),
}

pub enum MediaEvent {
    /// Newly prepared items only, in input order within each kind. Paste can
    /// skip unsupported inputs; `selected` includes them for the final notice.
    Prepared { context: MediaContext, media: DraftMedia, selected: usize, failure: Option<MediaError>,
        paste: bool, retired: bool, unused: DraftMedia },
    Recalled { context: MediaContext, key: Option<u64>, entry_id: String, result: Result<(String, DraftMedia), MediaError> },
    Preview { context: MediaContext, id: String, result: Result<DraftPreview, MediaError> },
    /// Private reclamation result; it never authorizes editor changes.
    Released(ReleaseOutcome),
}

struct Picked {
    kind: MediaKind, path: String, mime: &'static str, clipboard: Option<Vec<u8>>,
}

// Mirror the metadata allowlist in native-text-references.ts so an unsupported
// reference never reaches parseAgentRequest and retires the whole connection.
// The host still has final authority over filesystem scope and content.
fn supported_reference(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let suffix = name.rsplit('.').next().unwrap_or_default();
    ".editorconfig .env .gitattributes .gitignore .gitmodules .npmrc dockerfile gemfile license makefile procfile rakefile readme"
        .split_whitespace().any(|v| v == name.as_str())
        || "bash c cc cfg conf cpp cs csharp css csv dockerfile env go graphql gql h hpp htm html ini java js json jsonc jsx kt less lock log markdown md mdx mjs mts patch php py rb rs sass scss sh sql svelte swift toml ts tsx txt vue xml yaml yml zsh"
            .split_whitespace().any(|v| v == suffix)
}

fn classify(path: &Path, cwd: &str) -> Result<Picked, MediaError> {
    let failed = MediaError::InvalidPath;
    let absolute = path.to_str().ok_or(failed)?;
    // Check the lexical spelling before strip_prefix normalizes dots and separators.
    let absolute = if cfg!(windows) { absolute.replace('/', "\\") } else { absolute.to_owned() };
    if !valid_cwd(&absolute) || absolute.chars().any(char::is_control) { return Err(failed); }
    let name = path.file_name().and_then(|name| name.to_str()).ok_or(failed)?;
    // Node opens an absolute native image path. Only text references use slash-separated G1 paths.
    if let Some(mime) = pion_native_dev::image_attachment::image_attachment_mime(name) {
        return Ok(Picked { kind: MediaKind::Attachment, path: absolute, mime, clipboard: None });
    }
    if !valid_cwd(cwd) || !supported_reference(name) { return Err(failed); }
    let relative = path.strip_prefix(cwd).ok().and_then(Path::to_str).ok_or(failed)?;
    let path = if cfg!(windows) { relative.replace('\\', "/") } else { relative.to_owned() };
    if !reference_path(&path) { return Err(failed); }
    Ok(Picked { kind: MediaKind::Reference, path, mime: "text/plain", clipboard: None })
}

struct Batch {
    selected: usize,
    dropped: bool,
    paste: bool,
    retired: bool,
    picks: VecDeque<Result<Picked, MediaError>>,
    base: DraftMedia,
    media: DraftMedia,
    unused: DraftMedia,
}

impl Batch {
    fn accept(&mut self, context: &MediaContext, picked: &Picked, byte_len: Option<usize>, target: &Value, value: &Value) -> Result<(), MediaError> {
        let invalid = MediaError::InvalidReceipt;
        let key = picked.kind.receipt_key();
        if !exact(value, &["target", key]) || &value["target"] != target { return Err(invalid); }
        let item = &value[key];
        let name = Path::new(&picked.path).file_name().and_then(|name| name.to_str()).ok_or(invalid)?;
        let id = item["id"].as_str().ok_or(invalid)?;
        if item["name"].as_str() != Some(name) || item["mimeType"].as_str() != Some(picked.mime)
            || byte_len.is_some_and(|n| item["byteLength"].as_u64() != Some(n as u64))
            || (picked.kind == MediaKind::Reference && item["path"].as_str() != Some(picked.path.as_str()))
            || picked.kind.ids(&context.draft).iter().any(|prior| prior.as_str() == id)
            || self.media.attachments.iter().chain(&self.media.references).any(|prior| prior.id.as_str() == id)
        { return Err(invalid); }
        let empty = json!([]);
        let single = json!([item]);
        let added = match picked.kind {
            MediaKind::Attachment => DraftMedia::parse(&single, &empty),
            MediaKind::Reference => DraftMedia::parse(&empty, &single),
        }.ok_or(invalid)?;
        let mut next = self.media.clone();
        if self.retired || !next.append(added.clone(), &context.draft.text)
            || !self.base.clone().append(next.clone(), &context.draft.text)
        {
            self.unused = added;
            return Err(MediaError::DraftCapacity);
        }
        self.media = next;
        Ok(())
    }

    fn finish(self, context: MediaContext, failure: Option<MediaError>) -> MediaEvent {
        MediaEvent::Prepared { context, media: self.media, selected: self.selected, failure,
            paste: self.paste, retired: self.retired, unused: self.unused }
    }
}

enum Operation {
    Prepare(Batch),
    Recall { key: Option<u64>, entry_id: String },
    Preview(MediaKind, String),
    Release(VecDeque<(MediaKind, Vec<String>)>),
}
struct Intent { context: MediaContext, op: Operation }
struct Flight { ticket: u64, method: Method, picked: Option<Picked>, byte_len: Option<usize> }

enum Reply<'a> { Response(&'a Value), HostRejected(&'a str), NotSent }

pub struct BackendMedia {
    epoch: u64,
    stopped: bool,
    intent: Option<Intent>,
    flight: Option<Flight>,
    retired_flights: HashMap<u64, (Flight, Option<Intent>)>,
}

impl BackendMedia {
    pub fn new(epoch: u64) -> Self {
        Self { epoch, stopped: !(1..=SAFE).contains(&epoch), intent: None, flight: None, retired_flights: HashMap::new() }
    }

    /// After an actual guardian join no reply can arrive. This is not a clean
    /// close or a release ACK; the owner still retains its failure/close state.
    pub fn owner_joined(&mut self) {
        self.stopped = true;
        self.intent = None;
        self.flight = None;
        self.retired_flights.clear();
    }

    /// Actual RPC slot, including after a logical cancel/fault but before join.
    pub fn is_pending(&self) -> bool { self.flight.is_some() || !self.retired_flights.is_empty() }
    /// Includes queued work between requests in an explicit prepare batch.
    pub fn is_busy(&self) -> bool { self.intent.is_some() || self.flight.is_some() }

    fn admit(&mut self, context: &MediaContext) -> Result<(), &'static str> {
        if self.intent.as_ref().is_some_and(|i| i.context.selection != context.selection) { self.retire(); }
        let s = &context.selection;
        if self.stopped { return Err("media owner retired"); }
        if self.is_busy() { return Err("media lane busy"); }
        if s.route.is_empty() || !s.target.valid() || !(1..=SAFE).contains(&s.revision)
            || !valid_cwd(&s.target.cwd)
        { return Err("invalid media context"); }
        Ok(())
    }

    /// Supply the successful explicit chooser result and the context captured
    /// when opening it. The parent fences picker tokens and passes the fresh
    /// context independently to drive/on_event.
    pub fn prepare(&mut self, context: MediaContext, base: DraftMedia, paths: Vec<PathBuf>) -> Result<(), &'static str> {
        self.prepare_paths(context, base, paths, false, false)
    }

    fn prepare_paths(&mut self, context: MediaContext, base: DraftMedia, paths: Vec<PathBuf>, dropped: bool, paste: bool) -> Result<(), &'static str> {
        self.admit(&context)?;
        if paths.is_empty() { return Err("invalid media batch size"); }
        let selected = paths.len();
        let mut picks = VecDeque::with_capacity(selected);
        let mut seen = HashSet::new();
        for path in paths {
            let pick = classify(&path, &context.selection.target.cwd);
            if paste && !pick.as_ref().is_ok_and(|p| seen.insert(p.path.clone())) {
                continue;
            }
            let failed = pick.is_err();
            picks.push_back(pick);
            if failed { break; }
        }
        self.queue_prepare(context, base, selected, dropped, paste, picks)
    }

    fn queue_prepare(&mut self, context: MediaContext, base: DraftMedia, selected: usize, dropped: bool, paste: bool,
        picks: VecDeque<Result<Picked, MediaError>>) -> Result<(), &'static str> {
        if base.attachment_ids() != context.draft.attachment_ids || base.reference_ids() != context.draft.reference_ids
            || !base.clone().append(DraftMedia::default(), &context.draft.text)
        { return Err("invalid media base draft"); }
        self.intent = Some(Intent { context, op: Operation::Prepare(Batch {
            selected, dropped, paste, retired: false, picks, base, media: DraftMedia::default(), unused: DraftMedia::default(),
        }) });
        Ok(())
    }

    pub fn prepare_drop(&mut self, context: MediaContext, base: DraftMedia, paths: Vec<PathBuf>) -> Result<(), &'static str> {
        self.prepare_paths(context, base, paths, true, false)
    }

    pub fn prepare_pasted_files(&mut self, context: MediaContext, base: DraftMedia, paths: Vec<PathBuf>) -> Result<(), &'static str> {
        self.prepare_paths(context, base, paths, true, true)
    }

    pub fn prepare_pasted_image(&mut self, context: MediaContext, base: DraftMedia, mime: &'static str, bytes: Vec<u8>) -> Result<(), &'static str> {
        self.admit(&context)?;
        let name = match mime {
            "image/png" => "Clipboard image.png",
            "image/jpeg" => "Clipboard image.jpg",
            _ => return Err("unsupported clipboard image"),
        };
        let pick = Picked { kind: MediaKind::Attachment, path: name.into(), mime, clipboard: Some(bytes) };
        self.queue_prepare(context, base, 1, true, true, VecDeque::from([Ok(pick)]))
    }

    pub fn pending_recall(&self) -> Option<(&MediaContext, u64)> {
        let Intent { context, op: Operation::Recall { key: Some(key), .. } } = self.intent.as_ref()? else { return None; };
        Some((context, *key))
    }

    pub fn recall(&mut self, context: MediaContext, key: u64, entry_id: String) -> Result<(), &'static str> {
        // Background release receipts have no editor effect. Keep the RPC, yield the lane to ↑/↓.
        if matches!(self.intent.as_ref().map(|i| &i.op), Some(Operation::Release(_))) { self.retire(); }
        self.admit(&context)?;
        self.intent = Some(Intent { context, op: Operation::Recall { key: Some(key), entry_id } });
        Ok(())
    }

    pub fn deactivate(&mut self) {
        // The OS picker is allowed to complete before reactivation. Drop and
        // preview intents lose display authority immediately on deactivation.
        if self.intent.as_ref().is_some_and(|i| matches!(&i.op, Operation::Preview(..) | Operation::Recall { .. })
            || matches!(&i.op, Operation::Prepare(batch) if batch.dropped)) { self.retire(); }
    }

    pub fn preview(&mut self, context: MediaContext, id: &str) -> Result<(), &'static str> {
        self.admit(&context)?;
        let kind = if MediaKind::Reference.valid_id(id) { MediaKind::Reference } else { MediaKind::Attachment };
        if !kind.valid_id(id) || !kind.ids(&context.draft).iter().any(|v| v == id) {
            return Err("preview attachment not in draft");
        }
        self.intent = Some(Intent { context, op: Operation::Preview(kind, id.to_owned()) });
        Ok(())
    }

    /// Reclaim only after the parent's explicit removal has a positive journal
    /// receipt. The current draft must already exclude this ID.
    pub fn release(&mut self, context: MediaContext, kind: MediaKind, id: &str) -> Result<(), &'static str> {
        self.release_groups(context, vec![(kind, vec![id.to_owned()])])
    }

    /// Fresh unused receipts or retired history media after the journal catches up.
    pub fn release_unused(&mut self, context: MediaContext, media: DraftMedia, unused: DraftMedia) -> Result<(), &'static str> {
        self.release_groups(context, vec![
            (MediaKind::Attachment, media.attachment_ids().into_iter().chain(unused.attachment_ids()).collect()),
            (MediaKind::Reference, media.reference_ids().into_iter().chain(unused.reference_ids()).collect()),
        ])
    }

    fn release_groups(&mut self, context: MediaContext, mut groups: Vec<(MediaKind, Vec<String>)>) -> Result<(), &'static str> {
        self.admit(&context)?;
        groups.retain(|(_, ids)| !ids.is_empty());
        if groups.iter().any(|(kind, ids)| ids.iter().any(|id| {
            !kind.valid_id(id) || kind.ids(&context.draft).contains(id)
        })) { return Err("release item still in draft or invalid"); }
        if !groups.is_empty() {
            self.intent = Some(Intent { context, op: Operation::Release(groups.into()) });
        }
        Ok(())
    }

    /// Call synchronously on hide, navigation, cancelled preview, IME/editor
    /// authority loss, etc., even if an unchanged receipt may later reappear.
    /// Retire adoption, keeping submitted RPCs in their original slot. Paste
    /// may retain exact receipts for reclamation if the original scope survives.
    pub fn retire(&mut self) {
        match self.intent.as_mut().map(|i| &mut i.op) {
            Some(Operation::Prepare(batch)) if self.flight.is_some() || !batch.media.is_empty() => {
                batch.retired = true;
                batch.picks.clear();
            }
            Some(Operation::Recall { key, .. }) if self.flight.is_some() => *key = None,
            Some(Operation::Release(groups)) if self.flight.is_some() => groups.truncate(1),
            _ => self.intent = None,
        }
        if let Some(flight) = self.flight.take() {
            self.retired_flights.insert(flight.ticket, (flight, self.intent.take()));
        }
    }

    fn observe(&mut self, current: Option<&MediaContext>) {
        if self.intent.as_ref().is_some_and(|i| Some(&i.context) != current) { self.retire(); }
    }

    /// Pass None when the editor/view is unavailable or IME blocks adoption.
    /// At most one request enters the shared owner per call. Deliver returned
    /// events synchronously, rechecking the context before editor adoption.
    pub fn drive(&mut self, owner: &mut ReadOnlyOwner, tickets: &Cell<u64>, current: Option<&MediaContext>) -> Option<MediaEvent> {
        if owner.connection_epoch() != self.epoch { return None; }
        self.observe(current);
        if self.stopped || self.flight.is_some() { return None; }
        let intent = self.intent.as_mut()?;
        let s = &intent.context.selection;
        let target = s.target.wire(s.revision);
        let (method, params, mut picked) = match &mut intent.op {
            Operation::Prepare(batch) => loop {
                let picked = match batch.picks.pop_front() {
                    Some(Ok(picked)) => picked,
                    Some(Err(error)) => return self.finish_unsent(error),
                    None => return self.finish_prepared(None),
                };
                if picked.clipboard.is_some() {
                    break (Method::AttachmentsImportClipboard, target, Some(picked));
                }
                break (picked.kind.prepare(), json!({"target": target, "path": picked.path}), Some(picked));
            }
            Operation::Recall { entry_id, .. } => (Method::AttachmentsRecall,
                json!({"target": target, "entryId": entry_id}), None),
            Operation::Preview(kind, id) => (match kind {
                MediaKind::Attachment => Method::AttachmentsPreview,
                MediaKind::Reference => Method::ReferencesPreview,
            }, json!({"target": target, "id": id}), None),
            Operation::Release(groups) => {
                let (kind, ids) = groups.front()?;
                (kind.release(), json!({"target": target, "ids": ids}), None)
            }
        };
        if owner.mode() != AgentMode::Interactive {
            return self.finish_unsent(MediaError::NotSent("interactive media owner required"));
        }
        let Some(ticket) = tickets.get().checked_add(1).filter(|n| *n <= SAFE) else {
            return self.finish_unsent(MediaError::NotSent("media ticket exhausted"));
        };
        tickets.set(ticket);
        let mut byte_len = None;
        let result = if let Some(p) = picked.as_mut() && let Some(bytes) = p.clipboard.take() {
            byte_len = Some(bytes.len());
            owner.import_clipboard_image(params, p.mime, bytes, ticket)
        } else {
            owner.request(method, params, ticket)
        };
        if let Err(reason) = result { return self.finish_unsent(MediaError::NotSent(reason)); }
        self.flight = Some(Flight { ticket, method, picked, byte_len });
        None
    }

    /// Feed events only from the parent's actual owner (Rejected lacks its own
    /// epoch). A fault retires admission immediately; only exact completion or
    /// actual Closed frees a submitted RPC. No logical timeout drives retries.
    pub fn on_event(&mut self, owner_epoch: u64, event: &OwnerEvent, current: Option<&MediaContext>) -> Option<MediaEvent> {
        if owner_epoch != self.epoch { return None; }
        self.observe(current);
        let ticket = match event {
            OwnerEvent::Response(r) if r.connection_epoch == self.epoch => Some(r.ticket),
            OwnerEvent::Rejected { ticket } => Some(*ticket),
            _ => None,
        };
        if let Some(ticket) = ticket.filter(|ticket| self.retired_flights.contains_key(ticket)) {
            let (flight, intent) = self.retired_flights.remove(&ticket)?;
            let active_flight = self.flight.replace(flight);
            let active_intent = std::mem::replace(&mut self.intent, intent);
            let result = self.receive_event(event);
            if let Some(flight) = self.flight.take() {
                self.retired_flights.insert(flight.ticket, (flight, self.intent.take()));
            }
            self.flight = active_flight;
            self.intent = active_intent;
            return result;
        }
        self.receive_event(event)
    }

    fn receive_event(&mut self, event: &OwnerEvent) -> Option<MediaEvent> {
        match event {
            OwnerEvent::Fault { epoch, .. } | OwnerEvent::Closed { epoch } if *epoch == self.epoch => {
                self.stopped = true;
                let submitted = self.is_pending();
                let intent = self.intent.take().or_else(|| self.retired_flights.values_mut().find_map(|(_, intent)| {
                    if intent.as_ref().is_some_and(|intent| matches!(intent.op, Operation::Release(..))) { intent.take() } else { None }
                }));
                if matches!(event, OwnerEvent::Closed { .. }) { self.flight = None; self.retired_flights.clear(); }
                let intent = intent?;
                // A dead owner cannot supply usable prepared IDs or a preview.
                if matches!(intent.op, Operation::Release(..)) {
                    let error = MediaError::OwnerUnavailable;
                    let outcome = if submitted { ReleaseOutcome::Unknown(error) } else { ReleaseOutcome::NotSent(error) };
                    return Some(MediaEvent::Released(outcome));
                }
                return None;
            }
            _ => {}
        }
        let flight = self.flight.as_ref()?;
        let reply = match event {
            OwnerEvent::Response(r) if r.connection_epoch == self.epoch && r.ticket == flight.ticket && r.method == flight.method =>
                match &r.result { Ok(v) => Reply::Response(v), Err(code) => Reply::HostRejected(code) },
            OwnerEvent::Rejected { ticket } if *ticket == flight.ticket => Reply::NotSent,
            _ => return None,
        };
        let flight = self.flight.take()?;
        let intent = self.intent.as_mut()?;
        let context = &intent.context;
        let target = context.selection.target.wire(context.selection.revision);
        if let Operation::Prepare(batch) = &mut intent.op {
            let error = match reply {
                Reply::Response(v) => flight.picked.as_ref().ok_or(MediaError::InvalidReceipt)
                    .and_then(|p| batch.accept(context, p, flight.byte_len, &target, v)).err(),
                // Continue with distinct inputs only; a failed request is never re-issued.
                Reply::HostRejected("operation-failed") if batch.paste && flight.byte_len.is_none() => None,
                Reply::HostRejected(_) => Some(MediaError::HostRejected),
                Reply::NotSent => Some(MediaError::NotSent("media transport rejected")),
            };
            if error.is_some() || batch.picks.is_empty() { return self.finish_prepared(error); }
            return None; // drive the next request with a fresh current context
        }
        if let Operation::Release(groups) = &mut intent.op
            && matches!(reply, Reply::Response(v) if exact(v, &["target"]) && v["target"] == target)
        {
            groups.pop_front();
            if !groups.is_empty() { return None; }
        }
        let Intent { context, op } = self.intent.take()?;
        match op {
            Operation::Recall { key, entry_id } => {
                let result = match reply {
                    Reply::Response(v) => decode_recall(v, &target, &entry_id).ok_or(MediaError::InvalidReceipt),
                    Reply::HostRejected(_) => Err(MediaError::HostRejected),
                    Reply::NotSent => Err(MediaError::NotSent("media transport rejected")),
                };
                Some(MediaEvent::Recalled { context, key, entry_id, result })
            }
            Operation::Preview(kind, id) => {
                let result = match reply {
                    Reply::Response(v) => match kind {
                        MediaKind::Attachment => decode_preview(v, &target, &id).map(DraftPreview::Image),
                        MediaKind::Reference => decode_text_preview(v, &id),
                    }.ok_or(MediaError::InvalidReceipt),
                    Reply::HostRejected(_) => Err(MediaError::HostRejected),
                    Reply::NotSent => Err(MediaError::NotSent("media transport rejected")),
                };
                Some(MediaEvent::Preview { context, id, result })
            }
            Operation::Release(..) => {
                let outcome = match reply {
                    Reply::Response(v) if exact(v, &["target"]) && v["target"] == target => ReleaseOutcome::Released,
                    Reply::Response(_) => ReleaseOutcome::Unknown(MediaError::InvalidReceipt),
                    Reply::HostRejected(_) => ReleaseOutcome::Unknown(MediaError::HostRejected),
                    Reply::NotSent => ReleaseOutcome::NotSent(MediaError::NotSent("media transport rejected")),
                };
                Some(MediaEvent::Released(outcome))
            }
            Operation::Prepare(_) => None,
        }
    }

    fn finish_unsent(&mut self, error: MediaError) -> Option<MediaEvent> {
        let Intent { context, op, .. } = self.intent.take()?;
        Some(match op {
            Operation::Prepare(batch) => batch.finish(context, Some(error)),
            Operation::Recall { key, entry_id } => MediaEvent::Recalled { context, key, entry_id, result: Err(error) },
            Operation::Preview(_, id) => MediaEvent::Preview { context, id, result: Err(error) },
            Operation::Release(..) => MediaEvent::Released(ReleaseOutcome::NotSent(error)),
        })
    }

    fn finish_prepared(&mut self, failure: Option<MediaError>) -> Option<MediaEvent> {
        let Intent { context, op: Operation::Prepare(batch), .. } = self.intent.take()? else { return None; };
        Some(batch.finish(context, failure))
    }
}

fn exact(value: &Value, keys: &[&str]) -> bool {
    value.as_object().is_some_and(|o| o.len() == keys.len() && keys.iter().all(|k| o.contains_key(*k)))
}

fn decode_recall(value: &Value, target: &Value, entry_id: &str) -> Option<(String, DraftMedia)> {
    if &value["target"] != target || value["entryId"].as_str()? != entry_id { return None; }
    let media = DraftMedia::parse(&value["attachments"], &value["references"])?;
    Some((value["text"].as_str()?.into(), media))
}

fn decode_text_preview(value: &Value, id: &str) -> Option<DraftPreview> {
    if !exact(value, &["id", "text", "truncated"]) || value["id"].as_str()? != id { return None; }
    let text = value["text"].as_str()?;
    Some(DraftPreview::Text { text: text.into(), truncated: value["truncated"].as_bool()? })
}

fn decode_preview(value: &Value, target: &Value, id: &str) -> Option<MediaPreview> {
    if !exact(value, &["target", "id", "thumbnail"]) || &value["target"] != target
        || value["id"].as_str()? != id { return None; }
    decode_thumbnail(&value["thumbnail"])
}

#[cfg(test)]
mod tests {
    use super::*;
    use pion_native_dev::{agent_wire::Response, conversation_state::ConversationTarget};

    const ID: &str = "attachment-00000000-0000-4000-8000-000000000001";

    fn local(path: &str) -> String {
        if cfg!(windows) { format!("C:{}", path.replace('/', "\\")) } else { path.to_owned() }
    }

    fn context() -> MediaContext {
        MediaContext {
            selection: Selection { route: "draft".into(), target: ConversationTarget::new_session(local("/work")), revision: 1 },
            draft: DraftReceipt { revision: 0, text: String::new(), attachment_ids: vec![], reference_ids: vec![] },
        }
    }

    #[test]
    fn reference_preview_accepts_frame_text_and_has_no_path_fields() {
        let id = "reference-00000000-0000-4000-8000-000000000001";
        let valid = json!({"id": id, "text": "😀\n内容", "truncated": true});
        assert!(matches!(decode_text_preview(&valid, id), Some(DraftPreview::Text { text, truncated: true }) if text == "😀\n内容"));
        assert!(decode_text_preview(&valid, ID).is_none());
        let mut invalid = valid.clone();
        invalid["path"] = json!("/fixture/private.txt");
        assert!(decode_text_preview(&invalid, id).is_none());
        assert!(decode_text_preview(&json!({"id": id, "text": "😀".repeat(2049), "truncated": false}), id).is_some());
        assert!(matches!(decode_text_preview(&json!({"id": id, "text": "before\0after", "truncated": false}), id),
            Some(DraftPreview::Text { text, truncated: false }) if text == "before\0after"));
    }

    #[test]
    fn picker_paths_are_literal_and_reference_paths_require_exact_cwd() {
        let cwd = local("/work");
        assert_eq!(classify(Path::new(&local("/else/photo.JpEg")), &cwd).unwrap().kind, MediaKind::Attachment);
        assert_eq!(classify(Path::new(&local("/work/docs/readme.md")), &cwd).unwrap().path, "docs/readme.md");
        assert_eq!(classify(Path::new(&local("/work/readme.md")), &local("/")).unwrap().path, "work/readme.md");
        for path in ["/worktree/test.txt", "/work/./test.txt", "/work/dir/../test.txt", "/work//test.txt", "/work/.git/config.txt", "/work/unsupported.zip"] {
            assert!(classify(Path::new(&local(path)), &cwd).is_err(), "{path}");
        }
        assert!(classify(Path::new("test.txt"), &cwd).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn windows_images_keep_native_paths_and_references_use_wire_separators() {
        let cwd = r"C:\项目";
        let image = classify(Path::new(r"D:/相册\我的 图片.PNG"), cwd).unwrap();
        assert_eq!(image.path, r"D:\相册\我的 图片.PNG");
        let text = classify(Path::new(r"C:\项目/文档\说明.md"), cwd).unwrap();
        assert_eq!(text.path, "文档/说明.md");
        let unc = classify(Path::new(r"\\host\share\work\docs\README"), r"\\host\share\work").unwrap();
        assert_eq!(unc.path, "docs/README");
        for path in [r"D:\项目\a.txt", r"C:项目\a.png", r"\项目\a.png", r"C:\项目\..\a.png"] {
            assert!(classify(Path::new(path), cwd).is_err(), "{path}");
        }
    }

    #[test]
    fn picker_and_copied_files_share_all_desktop_image_formats() {
        let paths: Vec<PathBuf> = pion_native_dev::image_attachment::IMAGE_ATTACHMENT_TYPES.iter()
            .map(|(ext, _)| PathBuf::from(local(&format!("/outside/image.{}", ext.to_uppercase())))).collect();
        for (path, (_, mime)) in paths.iter().zip(pion_native_dev::image_attachment::IMAGE_ATTACHMENT_TYPES) {
            let picked = classify(path, &local("/work")).unwrap();
            assert_eq!(picked.kind, MediaKind::Attachment);
            assert_eq!(picked.mime, *mime);
        }
        let mut media = BackendMedia::new(7);
        media.prepare_pasted_files(context(), DraftMedia::default(), paths.clone()).unwrap();
        let Some(Intent { op: Operation::Prepare(batch), .. }) = media.intent else { panic!() };
        assert_eq!(batch.picks.len(), paths.len());
        assert!(batch.picks.into_iter().all(|pick| matches!(pick, Ok(Picked { kind: MediaKind::Attachment, .. }))));
    }

    #[test]
    fn picked_and_release_batches_accept_more_than_32_items() {
        let c = context();
        let mut media = BackendMedia::new(7);
        let paths = (0..40).map(|index| PathBuf::from(local(&format!("/work/{index}.png")))).collect();
        media.prepare(c.clone(), DraftMedia::default(), paths).unwrap();
        let Some(Intent { op: Operation::Prepare(batch), .. }) = media.intent.as_ref() else { panic!() };
        assert_eq!((batch.selected, batch.picks.len()), (40, 40));
        media.retire();
        let ids: Vec<_> = (0..40).map(|index| format!("attachment-00000000-0000-4000-8000-{index:012}")).collect();
        media.release_groups(c, vec![(MediaKind::Attachment, ids)]).unwrap();
        let Some(Intent { op: Operation::Release(groups), .. }) = media.intent else { panic!() };
        assert_eq!(groups[0].1.len(), 40);
    }

    #[test]
    fn first_failure_reports_only_current_successful_prefix() {
        let mut media = BackendMedia::new(7);
        let c = context();
        media.prepare(c.clone(), DraftMedia::default(), vec![local("/work/a.png").into(), local("/outside/b.txt").into(), local("/work/c.png").into()]).unwrap();
        // Model the first already-admitted request without starting an owner.
        let Some(Intent { op: Operation::Prepare(batch), .. }) = media.intent.as_mut() else { panic!() };
        let picked = batch.picks.pop_front().unwrap().unwrap();
        media.flight = Some(Flight { ticket: 2, method: Method::AttachmentsPrepare, picked: Some(picked), byte_len: None });
        let target = c.selection.target.wire(1);
        let reply = OwnerEvent::Response(Response { connection_epoch: 7, ticket: 2, id: 2, method: Method::AttachmentsPrepare,
            result: Ok(json!({"target":target, "attachment":{"id":ID, "name":"a.png", "mimeType":"image/png", "width":1, "height":1, "byteLength":67}})) });
        assert!(media.on_event(7, &reply, Some(&c)).is_none());
        assert!(!media.is_pending() && media.is_busy());
        let mut owner = ReadOnlyOwner::new_interactive(7);
        let tickets = Cell::new(2);
        let Some(MediaEvent::Prepared { media: added, selected: 3, failure: Some(MediaError::InvalidPath), .. }) =
            media.drive(&mut owner, &tickets, Some(&c)) else { panic!() };
        assert_eq!(added.attachments[0].id, ID);
        assert_eq!(tickets.get(), 2);
        assert!(!media.is_busy());
    }

    #[test]
    fn pasted_files_keep_supported_paths_in_order_around_omissions() {
        let mut media = BackendMedia::new(7);
        let paths = ["/work/a.png", "/work/unsupported.zip", "/work/README", "/else/outside.txt", "/work/b.jpg"];
        media.prepare_pasted_files(context(), DraftMedia::default(), paths.map(|p| PathBuf::from(local(p))).into()).unwrap();
        let Some(Intent { op: Operation::Prepare(batch), .. }) = media.intent else { panic!() };
        assert_eq!(batch.selected, 5);
        let paths: Vec<_> = batch.picks.into_iter().map(|pick| pick.unwrap().path).collect();
        assert_eq!(paths, [local("/work/a.png"), "README".to_owned(), local("/work/b.jpg")]);
    }

    #[test]
    fn retired_clipboard_import_keeps_exact_receipt_only_for_reclamation() {
        let mut media = BackendMedia::new(7);
        let c = context();
        media.prepare_pasted_image(c.clone(), DraftMedia::default(), "image/png", vec![0; 67]).unwrap();
        let Some(Intent { op: Operation::Prepare(batch), .. }) = media.intent.as_mut() else { panic!() };
        let mut picked = batch.picks.pop_front().unwrap().unwrap();
        let byte_len = picked.clipboard.take().map(|bytes| bytes.len());
        media.flight = Some(Flight { ticket: 2, method: Method::AttachmentsImportClipboard, picked: Some(picked), byte_len });
        let response = |method| OwnerEvent::Response(Response { connection_epoch: 7, ticket: 2, id: 2, method,
            result: Ok(json!({"target": c.selection.target.wire(1), "attachment":
                {"id": ID, "name": "Clipboard image.png", "mimeType": "image/png", "width": 1, "height": 1, "byteLength": 67}})) });
        media.retire();
        assert!(media.on_event(7, &response(Method::AttachmentsPrepare), Some(&c)).is_none());
        assert!(media.is_pending());
        let Some(MediaEvent::Prepared { media: added, paste: true, retired: true, unused, .. }) =
            media.on_event(7, &response(Method::AttachmentsImportClipboard), Some(&c)) else { panic!() };
        assert!(added.is_empty());
        assert_eq!(unused.attachments[0].id, ID);
    }

    #[test]
    fn source_switch_parks_original_rpc_and_late_reply_keeps_new_batch() {
        let mut media = BackendMedia::new(7);
        let old = context();
        media.prepare(old.clone(), DraftMedia::default(), vec![local("/work/a.png").into()]).unwrap();
        let Some(Intent { op: Operation::Prepare(batch), .. }) = media.intent.as_mut() else { panic!() };
        let picked = batch.picks.pop_front().unwrap().unwrap();
        media.flight = Some(Flight { ticket: 2, method: Method::AttachmentsPrepare, picked: Some(picked), byte_len: None });
        let mut new = old.clone();
        new.selection.route = "other".into();
        new.selection.revision += 1;
        media.prepare(new.clone(), DraftMedia::default(), vec![local("/work/b.png").into()]).unwrap();
        assert!(media.is_pending() && media.is_busy());
        let event = OwnerEvent::Response(Response { connection_epoch: 7, ticket: 2, id: 2, method: Method::AttachmentsPrepare,
            result: Ok(json!({"target":old.selection.target.wire(1), "attachment":{"id":ID,
                "name":"a.png", "mimeType":"image/png", "width":1, "height":1,"byteLength":67}})) });
        assert!(matches!(media.on_event(7, &event, Some(&new)),
            Some(MediaEvent::Prepared { retired: true, context, .. }) if context == old));
        assert_eq!(media.intent.as_ref().unwrap().context, new);
        assert!(!media.is_pending() && media.is_busy());
    }

    #[test]
    fn input_history_late_recall_retires_its_own_ids_and_leaves_the_new_request() {
        let mut c = context();
        c.selection.target.session_id = Some("session".into());
        c.selection.target.session_path = Some(local("/work/history.jsonl"));
        let mut media = BackendMedia::new(7);
        media.recall(c.clone(), 10, "first".into()).unwrap();
        media.flight = Some(Flight { ticket: 2, method: Method::AttachmentsRecall, picked: None, byte_len: None });
        media.retire();
        media.recall(c.clone(), 20, "second".into()).unwrap();
        let reply = OwnerEvent::Response(Response { connection_epoch: 7, ticket: 2, id: 2, method: Method::AttachmentsRecall,
            result: Ok(json!({"target": c.selection.target.wire(1), "entryId": "first", "text": "", "references": [],
                "attachments": [{"id": ID, "name": "image-1.png", "mimeType": "image/png", "width": 0, "height": 0, "byteLength": 7}]})) });
        assert!(matches!(media.on_event(7, &reply, Some(&c)),
            Some(MediaEvent::Recalled { key: None, result: Ok((_, retired)), .. }) if retired.attachment_ids() == [ID]));
        assert_eq!(media.pending_recall(), Some((&c, 20)));
    }

    #[test]
    fn retirement_and_fault_hold_actual_rpc_until_exact_close() {
        let mut media = BackendMedia::new(7);
        let c = context();
        let mut unremoved = c.clone();
        unremoved.draft.attachment_ids.push(ID.into());
        assert!(media.release(unremoved, MediaKind::Attachment, ID).is_err());
        media.release(c.clone(), MediaKind::Attachment, ID).unwrap();
        media.flight = Some(Flight { ticket: 2, method: Method::AttachmentsRelease, picked: None, byte_len: None });
        media.retire();
        assert!(media.on_event(7, &OwnerEvent::Rejected { ticket: 1 }, Some(&c)).is_none());
        assert!(matches!(media.on_event(7, &OwnerEvent::Fault { epoch: 7, code: "test" }, Some(&c)),
            Some(MediaEvent::Released(ReleaseOutcome::Unknown(MediaError::OwnerUnavailable)))));
        assert!(media.is_pending());
        media.on_event(7, &OwnerEvent::Closed { epoch: 7 }, None);
        assert!(!media.is_pending());
        assert!(media.preview(c, ID).is_err());
    }
}
