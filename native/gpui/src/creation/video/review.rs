//! A local read of the current clip or media node. The confirm button owns the exact project
//! revision and clip that produced the visible request, never a saved draft.
use super::*;
use crate::controls::primary_activation;
use gpui::{AnyElement, FocusHandle, MouseDownEvent, point};

pub(super) struct Review {
    focus: FocusHandle,
    previous: Option<FocusHandle>,
    args: Value,
    requested: bool,
    plan: Value,
}

impl Review {
    pub(super) fn invalidate(&mut self) {
        self.requested = false;
    }
}

impl CreationPanel {
    fn review_args(&self) -> Option<Value> {
        let project = &self.data["project"];
        if self.page == CreationPage::Nodes && !self.jobs_visible() {
            let node = find(&project["nodes"], &self.selected)?;
            return matches!(kind(node), "image" | "video").then(|| json!({"projectId":project["id"],
                "revision":project["revision"], "nodeId":id(node), "provider":node["settings"]["provider"]}));
        }
        let (lane, clip) = generation(self.sequence()?, &self.video.track)?;
        (self.page == CreationPage::Video && !self.jobs_visible() && kind(clip) == "aiVideo" && lane["locked"] != true)
            .then(|| json!({"projectId":project["id"], "revision":project["revision"],
                "sequenceId":self.video.sequence, "trackId":id(clip), "provider":providers::clip(clip)}))
    }

    pub(in crate::creation) fn open_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(args) = self.review_args() else { return };
        if self.settings_composing(window, cx) { return; }
        self.video.stop();
        self.picker.retire();
        let previous = window.focused(cx);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.video.review = Some(Review { args, focus, previous, requested: false, plan: Value::Null });
        if self.page == CreationPage::Video { self.property_changed(cx); }
        self.flush_properties(cx);
        cx.notify();
    }

    pub(in crate::creation) fn request_review(&mut self, cx: &mut Context<Self>) {
        if !self.ready() || self.properties_pending() { return; }
        let Some(review) = &self.video.review else { return };
        let Some(args) = self.review_args() else { self.video.review = None; return };
        if ["projectId","sequenceId","trackId","nodeId"].iter().any(|&k| args[k] != review.args[k]) {
            self.video.review = None;
            return;
        }
        if review.requested && review.args == args { return; }
        let focus = review.focus.clone();
        let requested = self.preview_request(focus, args.clone(), cx);
        if let Some(review) = &mut self.video.review {
            // A prior revision can still own the read slot. Its reply releases
            // the slot and schedules this revision without enabling confirmation.
            review.requested = requested;
            review.args = args;
            review.plan = Value::Null;
        }
    }

    pub(in crate::creation) fn review_reply(&mut self, focus: FocusHandle, mut payload: Value) {
        let Some(r) = self.video.review.as_mut().filter(|r| r.focus == focus && r.requested) else { return };
        r.plan = if payload["generationPreview"].is_object() {
            let mut plan = payload["generationPreview"].take();
            plan["status"] = json!("preview");
            plan
        } else { json!({"issue":payload["error"].as_str().unwrap_or("预览失败，请重新打开预览。")}) };
    }

    fn dismiss_review(&mut self, focus: &FocusHandle, restore: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.video.review.take_if(|r| r.focus == *focus) else { return };
        if restore && let Some(focus) = review.previous { window.focus(&focus, cx); }
        cx.notify();
    }

    pub(in crate::creation) fn dismiss_review_key(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(review) = &self.video.review else { return false };
        if self.picker.is_open("video-model") || self.settings_composing(window, cx) { return false; }
        let focus = review.focus.clone();
        self.dismiss_review(&focus, focus.contains_focused(window, cx), window, cx);
        true
    }

    fn can_confirm_review(&self, review: &Review) -> bool {
        self.ready() && !self.properties_pending() && review.requested && review.plan["input"].is_object()
            && !review.plan["issue"].is_string() && self.review_args().as_ref() == Some(&review.args)
    }

    fn confirm_review(&mut self, focus: &FocusHandle, args: &Value, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &self.video.review else { return };
        if &r.focus != focus || r.args != *args || !self.can_confirm_review(r) { return; }
        self.dismiss_review(focus, true, window, cx);
        self.send("generate.confirm", args.clone(), cx);
    }

    pub(in crate::creation) fn preview_button(&self, window: &mut Window, cx: &mut Context<Self>) -> style::Projected<Button> {
        let enabled = self.ready() || self.saving_properties();
        style::action("video-request-preview", "预览", enabled, self.wire.scope().epoch, self.palette, window, cx)
            .h(px(32.)).px_3().flex_none().text_size(px(16.)).text_color(rgb(self.palette.selection_ink()))
            .accessibility_label("预览生成请求")
            .on_click(cx.listener(|this, event, window, cx| {
                if primary_activation(event) && (this.ready() || this.saving_properties()) {
                    this.open_review(window, cx);
                    cx.stop_propagation();
                }
            }))
    }

    pub(in crate::creation) fn review_panel(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let review = self.video.review.as_ref()?;
        let plan = &review.plan;
        let args = &review.args;
        let p = self.palette;
        let viewport = window.viewport_size();
        // On wide desks the inspector stays usable beside the floating review.
        let side = self.video.inspector_bounds.get().filter(|b| self.page == CreationPage::Video && self.video.desk.inspector_visible()
            && b.left() >= px(432.) && b.size.height > px(0.));
        let space = side.map_or(viewport.width, |b| b.left());
        let w = (space - px(32.)).clamp(px(1.), px(588.));
        let h = (viewport.height - px(56.)).clamp(px(1.), px(520.));
        let ready = self.can_confirm_review(review);
        let (panel, option) = studio::floating("video-generation-review", p, window, cx);
        let button = |id: &'static str, title: &'static str, enabled: bool, submit: bool, window: &mut Window, cx: &mut Context<Self>| {
            let key = ElementId::from(id);
            let button = Button::new(key.clone()).disabled(!enabled).relative().rounded_full().h(px(38.)).px_4()
                .when(enabled, |b| b.cursor_pointer()).accessibility_label(title).focus_visible(|s| s.underline());
            let (button, lift) = style::feedback(button, key, self.wire.scope().epoch, enabled, p, window, cx);
            let color = if !enabled { p.colors().muted } else if submit { p.selection_ink() } else { p.colors().text };
            let args = args.clone();
            let focus = review.focus.clone();
            style::Projected(button.children(option.as_ref().map(|layer| layer(19., lift)))).text_color(rgb(color))
                .text_size(px(17.)).child(title).on_click(cx.listener(move |this, event, window, cx| {
                    if !primary_activation(event) { return; }
                    if submit { this.confirm_review(&focus, &args, window, cx); }
                    else { this.dismiss_review(&focus, true, window, cx); }
                    cx.stop_propagation();
                }))
        };
        let service = providers::title(label(&args["provider"]));
        let title = if self.page == CreationPage::Nodes { "节点生成预览" } else { "视频生成预览" };
        let head = style::actions().justify_between().flex_none().child(studio::heading(title))
            .child(studio::caption(service, p));
        let mut content = pane_scroll("generation-preview-body").gap_3().text_size(px(16.)).line_height(px(23.));
        if let Some(issue) = plan["issue"].as_str() {
            content = content.child(div().flex_none().text_color(rgb(p.selection_ink())).child(issue.to_owned()));
        }
        if plan["input"].is_object() { content = content.child(self.preview_details(plan)); }
        let footer = style::actions().justify_end().flex_none()
            .child(button("video-review-back", "返回编辑", true, false, window, cx))
            .child(button("video-review-submit", "确认生成", ready, true, window, cx));
        let outside = review.focus.clone();
        let body = panel.w(w).h(h).track_focus(&review.focus).child(head).child(content)
            .child(studio::caption(&images::preview_cost(plan, service), p).flex_none()).child(footer)
            .on_mouse_down_out(cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                if side.is_some() && (this.picker.is_open("video-model")
                    || this.video.inspector_bounds.get().is_some_and(|b| b.contains(&event.position))) { return; }
                this.dismiss_review(&outside, false, window, cx);
            }));
        let origin = point((space - w) / 2., (viewport.height - h) / 2.);
        Some(motion::popup(body, origin, p, window, cx))
    }
}
