//! Home/asset thumbnails and the video monitor share the non-blocking preview read slot.
use super::*;
use gpui::{Bounds, EntityId, HitboxBehavior, ObjectFit, Pixels, StyledImage, WeakEntity, img, retain_all};
use std::{path::Path, time::{Duration, Instant}};

enum Visit {
    Entered(Instant),
    Requested,
    Playing(String),
}

enum Preview {
    Visit(WeakEntity<Visit>),
    Live(Value),
    Poster(EntityId, String),
    Models(&'static str, &'static str, Option<String>),
    Review(gpui::FocusHandle),
}

// A cache read has its own ticket, so clicking a card while FFmpeg works still opens it.
pub(super) struct Hover {
    pub(super) wire: BusinessPanelState,
    pub(super) models: BusinessPanelState,
    pending: BTreeMap<u64, Preview>,
}

impl Hover {
    pub(super) fn new(tickets: Rc<Cell<u64>>) -> Self {
        Self { wire: BusinessPanelState::new("creation", tickets.clone()),
            models: BusinessPanelState::new("creation", tickets), pending: BTreeMap::new() }
    }

    pub(super) fn owner_closed(&mut self, epoch: u64) {
        self.wire.owner_closed(epoch);
        self.models.owner_closed(epoch);
        self.pending.retain(|_, target| match target {
            Preview::Models(..) => self.models.busy(),
            _ => self.wire.busy(),
        });
    }

    pub(super) fn set_scope(&mut self, scope: BusinessScope) {
        self.wire.set_scope(scope.clone());
        self.models.set_scope(scope);
    }
}

impl CreationPanel {
    pub(super) fn request_live(&mut self, owner: Value, cx: &mut Context<Self>) {
        if let Some(request) = self.hover.wire.request("playback.live", owner.clone()) {
            self.hover.pending.insert(request.ticket, Preview::Live(owner));
            cx.emit(request);
        }
    }

    pub(super) fn request_video_models(&mut self, provider: &'static str, cx: &mut Context<Self>) {
        self.request_models(provider, "video", cx);
    }

    pub(super) fn request_models(&mut self, provider: &'static str, kind: &'static str, cx: &mut Context<Self>) {
        self.request_catalog(provider, kind, None, cx);
    }

    pub(super) fn request_catalog(&mut self, provider: &'static str, kind: &'static str, model: Option<String>, cx: &mut Context<Self>) {
        let project = &self.data["project"];
        let mut args = json!({"projectId":project["id"],"revision":project["revision"],"kind":kind,"provider":provider});
        if self.page == CreationPage::Nodes { args["nodeId"] = json!(self.selected); }
        if let Some(id) = &model { args["model"] = json!(id); }
        if let Some(request) = self.hover.models.request("providers.models", args) {
            if self.page == CreationPage::Images {
                self.form["catalogRead"] = json!({"provider":provider,"model":model});
            }
            self.hover.pending.insert(request.ticket, Preview::Models(provider, kind, model));
            cx.emit(request);
        }
    }

    fn receive_models(&mut self, provider: &str, kind: &str, model: Option<String>, mut result: Value) {
        let catalog = result["modelCatalog"].take();
        let valid = catalog["provider"] == provider && catalog["kind"] == kind;
        let error = result["error"].as_str().unwrap_or("读取模型失败，请刷新。");
        if let Some(model) = model {
            // A description belongs to the selected model, not to the whole list.
            if self.form["catalogRead"]["model"] == model && self.form["image"][provider]["model"] == model {
                if valid && let Some(spec) = rows(&catalog["models"]).iter()
                    .find(|s| s["model"] == model && providers::output_kind(s) == kind) {
                    self.form["image"][provider]["spec"] = spec.clone();
                } else { self.form["catalogRead"]["error"] = json!(error); }
            }
            return;
        }
        if valid && kind == "image" && self.form["catalogRead"]["provider"] == provider {
            let state = &mut self.form["image"][provider];
            if state["model"].is_string() && let Some(spec) = rows(&catalog["models"]).iter()
                .find(|s| s["model"] == state["model"] && providers::output_kind(s) == kind) {
                state["spec"] = spec.clone();
            }
        }
        self.data[providers::model_cache(kind)][provider] = if valid { catalog } else { json!({"error":error}) };
        if self.picker.is_open("video-model") || self.picker.is_open("node-model") || self.picker.is_open("creation-model-family") {
            self.picker.choices_changed();
        }
    }

    pub(super) fn request_poster(&mut self, editor: EntityId, sequence: String, cx: &mut Context<Self>) {
        let project = &self.data["project"];
        let args = json!({"projectId":project["id"], "revision":project["revision"], "sequenceId":sequence, "poster":true});
        if let Some(request) = self.hover.wire.request("preview", args) {
            self.hover.pending.insert(request.ticket, Preview::Poster(editor, sequence));
            cx.emit(request);
        }
    }

    pub(super) fn preview_request(&mut self, focus: gpui::FocusHandle, args: Value, cx: &mut Context<Self>) -> bool {
        let Some(request) = self.hover.wire.request("generate.preview", args) else { return false };
        self.hover.pending.insert(request.ticket, Preview::Review(focus));
        cx.emit(request);
        true
    }

    pub(super) fn reject_preview(&mut self, ticket: u64) -> bool {
        let Some(target) = self.hover.pending.remove(&ticket) else { return false };
        self.hover.wire.rejected(ticket);
        self.hover.models.rejected(ticket);
        match target {
            Preview::Live(owner) => self.live_reply(&owner, Value::Null),
            Preview::Review(focus) => self.review_reply(focus, Value::Null),
            Preview::Models(provider, kind, model) => self.receive_models(provider, kind, model, json!({})),
            Preview::Poster(editor, sequence) => self.video.poster_reply(editor, sequence, None),
            Preview::Visit(_) => {}
        }
        true
    }

    pub(super) fn receive_preview(&mut self, response: &Response, cx: &mut Context<Self>) -> bool {
        let Some(reply) = self.hover.wire.receive(response).or_else(|| self.hover.models.receive(response)) else { return false; };
        if let Some(target) = self.hover.pending.remove(&response.ticket) && reply.current {
            let stale = &reply.payload["staleProject"];
            if let (Some(id), Some(revision)) = (stale["id"].as_str(), stale["revision"].as_u64()) {
                if self.wire.pending_args("open").is_none() { self.project_changed(id, revision, cx); }
                cx.notify();
                return true;
            }
            match target {
                Preview::Review(focus) => self.review_reply(focus, reply.payload),
                Preview::Live(owner) => self.live_reply(&owner, reply.payload),
                Preview::Models(provider, kind, model) => self.receive_models(provider, kind, model, reply.payload),
                Preview::Poster(editor, sequence) => self.video.poster_reply(editor, sequence, reply.payload["poster"].as_str()),
                Preview::Visit(visit) => if let Some(path) = reply.payload["hover"].as_str() {
                    let _ = visit.update(cx, |state, _| *state = Visit::Playing(path.to_owned()));
                },
            }
        }
        self.request_review(cx);
        // A different card may have finished its dwell while this read was in flight.
        cx.notify();
        true
    }

    pub(super) fn hover_thumb(&self, item: &Value, slot: Bounds<Pixels>, width: f32, height: f32,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        self.hover_frame(item, slot, width, height, window, cx).unwrap_or_else(|| {
            let path = label(&item["thumbnail"]);
            self.thumb(path, width, height).when(path.is_empty(), |d| d.flex().items_center()
                .justify_center().text_size(px(36.)).text_color(rgb(self.palette.selection_ink())).child("▶"))
        })
    }

    pub(super) fn hover_frame(&self, item: &Value, slot: Bounds<Pixels>, width: f32, height: f32,
        window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let visible = slot.intersect(&window.content_mask().bounds);
        if item["kind"] != "video" || !self.ready() || self.palette == NativePalette::Contrast || cx.reduce_motion()
            || !window.is_visible() || !window.is_window_active() || !window.is_window_hovered()
            || window.last_input_was_keyboard() || window.last_input_was_touch() || cx.has_active_drag()
            || !visible.contains(&window.mouse_position()) || width <= 0. || height <= 0. {
            return None;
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
                return Some(self.thumb("", width, height).image_cache(retain_all(format!("hover-cache-{file}")))
                    .child(img(Path::new(file)).size_full().object_fit(ObjectFit::Contain).id(format!("hover-img-{file}"))));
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
                        this.hover.pending.insert(request.ticket, Preview::Visit(visit.downgrade()));
                        cx.emit(request);
                    }
                });
            }
            _ => {}
        }
        None
    }
}
