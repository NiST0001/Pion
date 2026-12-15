//! Private retained-media consumer on the existing interactive owner. List
//! metadata never carries bytes; preview is admitted only on disclosure.
use std::collections::{BTreeMap, BTreeSet};

use super::{BackendChat, BackendEvent, Incoming, Method, OwnerEvent, Selection, json};
use pion_native_dev::{agent_wire::GeneratedImageBinding, chat_state::EntryId, private_preview::MediaPreview,
    tool_activity::{ToolActivityCall, ToolStatus}, tool_images::RetainedToolImage};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Scope {
    owner: u64,
    selection: Selection,
    branch: u64,
    backend: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Anchor {
    assistant_key: u64,
    binding: GeneratedImageBinding,
}

/// Sealed binding to the current transcript result and retained original.
/// The UI may retain/compare this token, but must revalidate it at activation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolImageSource {
    key: u64,
    scope: Scope,
    anchor: Anchor,
    image: RetainedToolImage,
}
impl ToolImageSource {
    pub fn key(&self) -> u64 { self.key }
}

#[derive(Default)]
pub(super) struct ToolImages {
    visible: bool,
    scope: Option<Scope>,
    queried: BTreeSet<Anchor>,
    bindings: BTreeMap<Anchor, Binding>,
    key: u64,
    list: Option<ListFlight>,
    queued_preview: Option<ToolImageSource>,
    preview: Option<PreviewFlight>,
}

struct ListFlight { ticket: u64, source: Option<(Scope, Anchor)> }
struct PreviewFlight { ticket: u64, source: Option<ToolImageSource> }
struct Binding { source: ToolImageSource, preview: Preview }
enum Preview { Closed, Pending, Ready(MediaPreview), Failed }

impl ToolImages {
    /// Retire display authority while continuing to account for both actual RPCs.
    pub(super) fn retire(&mut self) {
        self.scope = None;
        self.queried.clear();
        self.bindings.clear();
        self.queued_preview = None;
        if let Some(list) = self.list.as_mut() { list.source = None; }
        if let Some(preview) = self.preview.as_mut() { preview.source = None; }
    }
    pub(super) fn closed(&mut self) {
        self.retire();
        self.list = None;
        self.preview = None;
    }
}

impl BackendChat {
    fn tool_image_scope(&self) -> Option<Scope> {
        if !self.tool_images.visible || !self.interactive || !self.panel_active() { return None; }
        Some(Scope { owner: self.epoch, selection: self.selection()?.clone(),
            branch: self.history()?.tool_image_branch(), backend: self.live.as_ref().map(|s| s.backend.clone()) })
    }

    /// Workspace visibility is independent of owner selection: child view,
    /// hidden panel and other offscreen parent views must pass false promptly.
    pub fn set_tool_images_visible(&mut self, visible: bool) -> bool {
        if self.tool_images.visible == visible { return false; }
        self.tool_images.visible = visible;
        if visible { self.sync_tool_images(); } else { self.tool_images.retire(); }
        true
    }

    /// Projection dirtiness only. Actual rendering still resolves the exact
    /// assistant and call through tool_image_source on the current document.
    pub fn tool_image_states(&self) -> Vec<(ToolImageSource, bool, bool)> {
        if self.tool_images.bindings.is_empty() { return Vec::new(); }
        self.tool_activity_groups().iter().flat_map(|group| group.calls.iter().filter_map(|call| {
            let source = self.tool_image_source(group.assistant_key, call)?;
            let ready = self.tool_image_preview(&source).is_some();
            let failed = self.tool_image_failed(&source);
            Some((source, ready, failed))
        })).collect()
    }

    /// Read-only render mapping. Neither row key nor a UI-supplied ID admits
    /// a preview operation; the private list and exact #101 result must agree.
    pub fn tool_image_source(&self, assistant_key: u64, call: &ToolActivityCall) -> Option<ToolImageSource> {
        let anchor = self.tool_image_anchor(assistant_key, call)?;
        let source = &self.tool_images.bindings.get(&anchor)?.source;
        self.current_image(source).map(|binding| binding.source.clone())
    }

    fn tool_image_anchor(&self, assistant_key: u64, call: &ToolActivityCall) -> Option<Anchor> {
        if call.status != ToolStatus::Succeeded || call.name != "oneiron_generate_image" { return None; }
        let result = call.result_entry_id.as_deref()?;
        let (key, EntryId::Sdk(assistant)) = self.history()?.tool_image_anchor(&call.call_id, result)? else { return None; };
        if key != assistant_key { return None; }
        let binding = GeneratedImageBinding::new(Some(&assistant), &call.call_id, result)?;
        Some(Anchor { assistant_key, binding })
    }

    fn current_image(&self, source: &ToolImageSource) -> Option<&Binding> {
        if self.tool_image_scope().as_ref() != Some(&source.scope) { return None; }
        self.tool_images.bindings.get(&source.anchor).filter(|binding| &binding.source == source)
    }

    pub fn tool_image_preview(&self, source: &ToolImageSource) -> Option<&MediaPreview> {
        match &self.current_image(source)?.preview { Preview::Ready(image) => Some(image), _ => None }
    }

    pub fn tool_image_failed(&self, source: &ToolImageSource) -> bool {
        self.current_image(source).is_some_and(|binding| matches!(&binding.preview, Preview::Failed))
    }

    /// Call only for the original explicit disclosure gesture.
    pub fn request_tool_image(&mut self, source: &ToolImageSource) -> Result<(), &'static str> {
        let binding = self.current_image(source).ok_or("tool image source retired")?;
        if !self.current_tool_image_anchors().contains(&source.anchor) {
            return Err("tool image result no longer present");
        }
        if matches!(&binding.preview, Preview::Ready(_) | Preview::Pending) { return Ok(()); }
        if self.tool_images.preview.is_some() || self.tool_images.queued_preview.is_some() {
            return Err("tool image preview pending");
        }
        // Both bound methods share the host's branch-query slot. Keep this one
        // explicit disclosure intent until the actual list request settles.
        if self.tool_images.list.is_some() {
            self.tool_images.queued_preview = Some(source.clone());
        } else {
            self.dispatch_tool_image_preview(source)?;
        }
        self.tool_images.bindings.get_mut(&source.anchor).unwrap().preview = Preview::Pending;
        Ok(())
    }

    fn dispatch_tool_image_preview(&mut self, source: &ToolImageSource) -> Result<(), &'static str> {
        let selection = &source.scope.selection;
        let target = selection.target.wire(selection.revision);
        let ticket = self.next_ticket()?;
        self.owner.borrow_mut().request(Method::GeneratedPreview, json!({"target":target,
            "id":source.image.document_id(), "binding":source.anchor.binding.wire()}), ticket)?;
        self.tool_images.preview = Some(PreviewFlight { ticket, source: Some(source.clone()) });
        Ok(())
    }

    /// Synchronous local retirement. No release, retry or other host action.
    pub fn hide_tool_image(&mut self, source: &ToolImageSource) {
        if let Some(binding) = self.tool_images.bindings.get_mut(&source.anchor).filter(|b| &b.source == source) {
            binding.preview = Preview::Closed;
        }
        if self.tool_images.queued_preview.as_ref() == Some(source) {
            self.tool_images.queued_preview = None;
        }
        if let Some(flight) = self.tool_images.preview.as_mut().filter(|f| f.source.as_ref() == Some(source)) {
            flight.source = None;
        }
    }

    fn current_tool_image_anchors(&self) -> BTreeSet<Anchor> {
        let Some(history) = self.history() else { return BTreeSet::new(); };
        history.tool_activity_groups().iter().flat_map(|group| {
            let key = group.assistant_key;
            group.calls.iter().filter_map(move |call| self.tool_image_anchor(key, call))
        }).collect()
    }

    fn apply_tool_image_list(&mut self, scope: Scope, anchor: Anchor, image: Option<RetainedToolImage>) -> bool {
        let lane = &mut self.tool_images;
        if lane.bindings.get(&anchor).map(|b| &b.source.image) == image.as_ref() { return false; }
        // Preserve disclosure state only for an unchanged row and document.
        lane.bindings.remove(&anchor);
        if let Some((image, key)) = image.zip(lane.key.checked_add(1)) {
            lane.key = key;
            let source = ToolImageSource { key, scope, anchor: anchor.clone(), image };
            lane.bindings.insert(anchor, Binding { source, preview: Preview::Closed });
        }
        true
    }

    pub(super) fn sync_tool_images(&mut self) -> bool {
        let scope = self.tool_image_scope();
        let mut changed = false;
        if self.tool_images.scope != scope {
            changed = !self.tool_images.bindings.is_empty();
            self.tool_images.retire();
            self.tool_images.scope = scope.clone();
        }
        let Some(scope) = scope else { return changed; };
        let anchors = self.current_tool_image_anchors();
        let lane = &mut self.tool_images;
        let count = lane.bindings.len();
        lane.bindings.retain(|anchor, _| anchors.contains(anchor));
        changed |= count != lane.bindings.len();
        lane.queried.retain(|anchor| anchors.contains(anchor));
        if let Some(flight) = lane.list.as_mut() {
            if flight.source.as_ref().is_some_and(|(_, anchor)| !anchors.contains(anchor)) { flight.source = None; }
        }
        if let Some(flight) = lane.preview.as_mut() {
            if flight.source.as_ref().is_some_and(|s| !anchors.contains(&s.anchor)) { flight.source = None; }
        }
        if lane.list.is_some() || lane.preview.is_some() { return changed; }
        let queued_preview = lane.queued_preview.take();
        if let Some(source) = queued_preview.filter(|s| self.current_image(s).is_some()) {
            if self.dispatch_tool_image_preview(&source).is_ok() { return changed; }
            self.tool_images.bindings.get_mut(&source.anchor).unwrap().preview = Preview::Failed;
            changed = true;
        }
        for anchor in anchors.into_iter().rev() {
            if !self.tool_images.queried.insert(anchor.clone()) { continue; }
            let target = scope.selection.target.wire(scope.selection.revision);
            if let Ok(ticket) = self.next_ticket() {
                if self.owner.borrow_mut().request(Method::GeneratedList,
                    json!({"target":target, "binding":anchor.binding.wire()}), ticket).is_ok() {
                    self.tool_images.list = Some(ListFlight { ticket, source: Some((scope, anchor)) });
                }
            }
            break;
        }
        changed
    }

    /// Consume only exact replies from the existing owner/pump. The notice is
    /// a refresh hint, never source authority. A near-simultaneous list/notice
    /// is recovered once the list settles, with no refresh while hidden.
    pub(super) fn tool_image_owner_event(&mut self, event: &OwnerEvent) -> Option<Option<BackendEvent>> {
        if let OwnerEvent::Domain(Incoming::Event { connection_epoch, channel, value, .. }) = event {
            if channel != "pion:native-generated-image" { return None; }
            if *connection_epoch == self.epoch && self.tool_image_scope().is_some_and(|scope|
                value["target"] == scope.selection.target.wire(scope.selection.revision)) {
                self.tool_images.queried.clear();
                if let Some(list) = self.tool_images.list.as_mut() { list.source = None; }
            }
            return Some(None);
        }
        let (ticket, method, value) = match event {
            OwnerEvent::Response(r) if r.connection_epoch == self.epoch => (r.ticket, Some(r.method), r.result.as_ref().ok()),
            OwnerEvent::Rejected { ticket } => (*ticket, None, None),
            _ => return None,
        };
        if self.tool_images.list.as_ref().is_some_and(|f| f.ticket == ticket)
            && method.is_none_or(|m| m == Method::GeneratedList) {
            let flight = self.tool_images.list.take().unwrap();
            if let Some((scope, anchor)) = flight.source.filter(|(scope, anchor)|
                self.tool_image_scope().as_ref() == Some(scope) && self.current_tool_image_anchors().contains(anchor)) {
                let target = scope.selection.target.wire(scope.selection.revision);
                let image = value.and_then(|v| RetainedToolImage::list(v, &target, &anchor.binding)).flatten();
                if self.apply_tool_image_list(scope, anchor, image) { return Some(Some(BackendEvent::Changed)); }
            }
            return Some(None);
        }
        if self.tool_images.preview.as_ref().is_some_and(|f| f.ticket == ticket)
            && method.is_none_or(|m| m == Method::GeneratedPreview) {
            let flight = self.tool_images.preview.take().unwrap();
            let Some(source) = flight.source.filter(|s| self.current_image(s).is_some()
                && self.current_tool_image_anchors().contains(&s.anchor)) else { return Some(None); };
            let target = source.scope.selection.target.wire(source.scope.selection.revision);
            let preview = value.and_then(|v| source.image.decode_preview(v, &target));
            if let Some(binding) = self.tool_images.bindings.get_mut(&source.anchor) {
                binding.preview = preview.map_or(Preview::Failed, Preview::Ready);
                return Some(Some(BackendEvent::Changed));
            }
            return Some(None);
        }
        None
    }
}
