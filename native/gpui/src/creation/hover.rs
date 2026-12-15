//! Home/asset thumbnails and the video monitor share the non-blocking preview read slot.
use super::*;
use gpui::{Bounds, HitboxBehavior, ObjectFit, Pixels, StyledImage, WeakEntity, img, retain_all};
use std::{path::Path, time::{Duration, Instant}};

enum Visit {
    Entered(Instant),
    Requested,
    Playing(String),
}

// A cache read has its own ticket, so clicking a card while FFmpeg works still opens it.
pub(super) struct Hover {
    pub(super) wire: BusinessPanelState,
    pending: Option<(u64, WeakEntity<Visit>)>,
    live: Option<(u64, Value)>,
}

impl Hover {
    pub(super) fn new(tickets: Rc<Cell<u64>>) -> Self {
        Self { wire: BusinessPanelState::new("creation", tickets), pending: None, live: None }
    }

}

impl CreationPanel {
    pub(super) fn request_live(&mut self, owner: Value, cx: &mut Context<Self>) {
        if let Some(request) = self.hover.wire.request("playback.live", owner.clone()) {
            self.hover.live = Some((request.ticket, owner));
            cx.emit(request);
        }
    }

    pub(super) fn reject_preview(&mut self, ticket: u64) -> bool {
        if self.hover.live.as_ref().is_some_and(|(id, _)| *id == ticket) {
            let (_, owner) = self.hover.live.take().unwrap();
            self.live_reply(&owner, Value::Null);
        } else if self.hover.pending.as_ref().is_some_and(|(id, _)| *id == ticket) {
            self.hover.pending = None;
        } else { return false; }
        self.hover.wire.rejected(ticket);
        true
    }

    pub(super) fn receive_preview(&mut self, response: &Response, cx: &mut Context<Self>) -> bool {
        let Some(reply) = self.hover.wire.receive(response) else { return false; };
        if reply.operation == "playback.live" {
            if let Some((_, owner)) = self.hover.live.take() && reply.current {
                self.live_reply(&owner, reply.payload);
            }
        } else if let Some((_, visit)) = self.hover.pending.take() && reply.current
            && let Some(path) = reply.payload["hover"].as_str() {
            let _ = visit.update(cx, |state, _| *state = Visit::Playing(path.to_owned()));
        }
        // A different card may have finished its dwell while this read was in flight.
        cx.notify();
        true
    }

    pub(super) fn hover_thumb(&self, item: &Value, slot: Bounds<Pixels>, width: f32, height: f32,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        let path = label(&item["thumbnail"]);
        let still = || self.thumb(path, width, height).when(path.is_empty(), |d| d.flex().items_center()
            .justify_center().text_size(px(36.)).text_color(rgb(self.palette.selection_ink())).child("▶"));
        let visible = slot.intersect(&window.content_mask().bounds);
        if item["kind"] != "video" || !self.ready() || self.palette == NativePalette::Contrast || cx.reduce_motion()
            || !window.is_visible() || !window.is_window_active() || !window.is_window_hovered()
            || window.last_input_was_keyboard() || window.last_input_was_touch() || cx.has_active_drag()
            || !visible.contains(&window.mouse_position()) || width <= 0. || height <= 0. {
            return still();
        }
        let project = &self.data["project"];
        let (owner, revision, kind) = if item["projectId"].is_string() {
            (&item["projectId"], &item["revision"], "sequenceId")
        } else { (&project["id"], &project["revision"], "assetId") };
        let id = &item["id"];
        let key = format!("creation-hover-{}-{owner}-{revision}-{kind}-{id}", self.wire.scope().epoch);
        let now = cx.background_executor().now();
        let visit = window.use_keyed_state(key, cx, |_, _| Visit::Entered(now));
        match visit.read(cx) {
            Visit::Playing(file) => {
                // GPUI advances an identified GIF on its own frame clock. Scope all its atlas frames to this visit.
                return self.thumb("", width, height).image_cache(retain_all(format!("hover-cache-{file}")))
                    .child(img(Path::new(file)).size_full().object_fit(ObjectFit::Contain).id(format!("hover-img-{file}")));
            }
            Visit::Entered(at) if now.saturating_duration_since(*at) < Duration::from_millis(180) => {
                window.request_animation_frame();
            }
            Visit::Entered(_) if !self.hover.wire.busy() => {
                let hit = window.insert_hitbox(visible, HitboxBehavior::Normal);
                let args = json!({"projectId":owner, "revision":revision, (kind):id});
                let visit = visit.downgrade();
                cx.defer_in(window, move |this, window, cx| {
                    if this.ready() && hit.is_hovered(window) && let Some(visit) = visit.upgrade()
                        && let Some(request) = this.hover.wire.request("hover", args) {
                        visit.update(cx, |state, _| *state = Visit::Requested);
                        this.hover.pending = Some((request.ticket, visit.downgrade()));
                        cx.emit(request);
                    }
                });
            }
            _ => {}
        }
        still()
    }
}
