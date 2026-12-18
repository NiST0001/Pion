//! Coalesce one burst per editor. Resolve a queued edit on the latest acknowledged
//! cut, even if the playhead or selected video has moved in the meantime.
use super::*;
use gpui_base::input::InputEvent;
use std::{collections::VecDeque, mem::swap, time::Duration};

#[derive(Clone, PartialEq)]
struct Target {
    sequence: String,
    track: String,
}

#[derive(Default)]
pub(in crate::creation::video) struct Autosave {
    pending: VecDeque<Target>,
    timer: Option<gpui::Task<()>>,
    composing: Option<gpui::AnyWeakEntity>,
    flight: Option<Target>,
    audio: Option<Target>,
    next_page: Option<CreationPage>,
}

impl CreationPanel {
    fn prop_target(&self) -> Target {
        Target { sequence: self.video.sequence.clone(), track: self.video.track.clone() }
    }

    pub(in crate::creation) fn watch_property<E: EventEmitter<InputEvent> + EntityInputHandler>(
        key: &str, input: &Entity<E>, window: &mut Window, cx: &mut Context<Self>,
    ) {
        let node = key.strip_prefix("node:").map(str::to_owned);
        if node.is_none() && (!key.contains("video:[") || key.ends_with("/search") || key.ends_with("/templateName")) { return; }
        // GPUI notifies on preedit, but only emits Change on committed text.
        // An older debounce or save receipt can arrive between the two.
        cx.observe_in(input, window, |this, input, window, cx| {
            if input.update(cx, |field, cx| field.marked_text_range(window, cx).is_some()) {
                this.video.save.composing = Some(input.into_any().downgrade());
                this.video.save.timer = None;
                cx.notify();
            } else if this.video.save.composing.as_ref().is_some_and(|e| e.entity_id() == input.entity_id()) {
                this.video.save.composing = None;
                if !this.video.save.pending.is_empty() || this.board.has_edits() { this.schedule_properties(cx); }
                cx.notify();
            }
        }).detach();
        cx.subscribe(input, move |this, _, event: &InputEvent, cx| {
            if !matches!(event, InputEvent::Change) { return; }
            if let Some(id) = node.as_ref() {
                this.node_prompt_changed(id, cx);
                if let Some(r) = &mut this.video.review { r.invalidate(); }
                this.schedule_properties(cx);
            } else { this.property_changed(cx); }
        }).detach();
    }

    pub(in crate::creation) fn property_changed(&mut self, cx: &mut Context<Self>) {
        let target = self.prop_target();
        if let Some(r) = &mut self.video.review { r.invalidate(); }
        if !self.video.save.pending.contains(&target) { self.video.save.pending.push_back(target); }
        self.schedule_properties(cx);
    }

    fn schedule_properties(&mut self, cx: &mut Context<Self>) {
        self.video.save.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(380)).await;
            let _ = this.update(cx, |this, cx| this.flush_properties(cx));
        }));
        cx.notify();
    }

    pub(super) fn property_action(&self, key: String, title: &str, window: &mut Window, cx: &mut Context<Self>,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static) -> style::Projected<Button> {
        self.action(key, title, window, cx, move |this, cx| {
            run(this, cx);
            this.property_changed(cx);
        })
    }

    // Only the synchronous inspector readers use this binding. Restore the visible
    // selection before dispatch so the viewing position still belongs to the user.
    fn with_property_target<R>(&mut self, target: &mut Target, read: impl FnOnce(&mut Self) -> R) -> R {
        let bind = |video: &mut VideoState, target: &mut Target| {
            swap(&mut video.sequence, &mut target.sequence);
            swap(&mut video.track, &mut target.track);
        };
        bind(&mut self.video, target);
        let result = read(self);
        bind(&mut self.video, target);
        result
    }

    pub(in crate::creation) fn flush_properties(&mut self, cx: &mut Context<Self>) {
        self.video.save.timer = None;
        if !self.ready() || self.composing_property() { return; }
        while let Some(mut target) = self.video.save.pending.pop_front() {
            let Some(lane) = find(&self.data["project"]["sequences"], &target.sequence)
                .and_then(|seq| owner(seq, &target.track)) else { continue };
            if lane["locked"] == true { continue; }
            let result = self.with_property_target(&mut target, |this| this.edited_sequence(cx));
            let (seq, edits) = match result {
                Ok(result) => result,
                Err(error) => {
                    self.video.save.audio = None;
                    self.video.review = None;
                    self.error = Some(error);
                    cx.notify();
                    continue;
                }
            };
            let changed = find(&self.data["project"]["sequences"], id(&seq)) != Some(&seq);
            if !changed && edits.is_empty() { continue; }
            self.video.save.flight = Some(target);
            let timing = json!({"sequenceId":id(&seq),"edits":edits});
            if !changed { self.send("timeline.edit", timing, cx); }
            else if edits.is_empty() { self.send("sequences.save", json!({"sequence":seq}), cx); }
            else {
                self.send("batch", json!({"edits":[
                    {"op":"sequences.save","args":{"sequence":seq}},
                    {"op":"timeline.edit","args":timing}
                ]}), cx);
            }
            return;
        }
        if self.page == CreationPage::Nodes && self.flush_nodes(cx) { return; }
        if let Some(target) = self.video.save.audio.take() && target == self.prop_target() {
            self.send("generate.prepare", json!({"inputs":[{"kind":"audio","provider":"local",
                "trackId":target.track,"sequenceId":target.sequence,"prompt":"","assetIds":[]}]}), cx);
        }
        self.request_review(cx);
    }

    fn composing_property(&self) -> bool {
        self.video.save.composing.as_ref().is_some_and(gpui::AnyWeakEntity::is_upgradable)
    }

    pub(in crate::creation::video) fn properties_pending(&self) -> bool {
        !self.video.save.pending.is_empty() || self.video.save.flight.is_some() || self.composing_property()
            || self.page == CreationPage::Nodes && self.board.has_edits()
    }

    pub(in crate::creation::video) fn saving_properties(&self) -> bool {
        self.enabled && self.wire.scope().active && self.video.save.flight.is_some()
    }

    pub(super) fn prepare_audio(&mut self, cx: &mut Context<Self>) {
        self.video.save.audio = Some(self.prop_target());
        self.property_changed(cx);
        self.flush_properties(cx);
    }

    pub(in crate::creation) fn finish_properties_before(&mut self, page: CreationPage, cx: &mut Context<Self>) -> bool {
        self.video.save.next_page = None;
        self.flush_properties(cx);
        if self.video.save.pending.is_empty() && !self.board.waiting_for_save() { return true; }
        self.video.save.next_page = Some(page);
        false
    }

    pub(in crate::creation) fn resume_properties(&mut self, cx: &mut Context<Self>) {
        let save = &mut self.video.save;
        if save.flight.take().is_some() { save.audio = None; self.video.review = None; }
        if self.board.save_failed() { self.video.review = None; save.next_page = None; }
        if save.timer.is_none() { self.flush_properties(cx); }
        if self.video.save.pending.is_empty() && !self.board.waiting_for_save() && let Some(page) = self.video.save.next_page.take() {
            self.show(page, cx);
        }
    }

    pub(in crate::creation) fn properties_saved(&mut self, project: &Value, cx: &App) {
        let Some(mut target) = self.video.save.flight.take() else { return };
        if self.video.project != id(project) { return; }
        let Some(seq) = find(&project["sequences"], &target.sequence) else { return };
        let Some(t) = subject(seq, &target.track) else { return };
        // A start-frame edit can move the subject out from under the playhead.
        // Keep this inspector on the same local frame unless the user already left.
        if target == self.prop_target() && let Some(before) = self.sequence().and_then(|s| subject(s, &target.track)) {
            let at = self.video.cursor;
            let pair = if ai(before) && contains(before, at) { Some((before, t)) }
                else { clip_at(before, at).and_then(|c| find(&t["clips"], id(c)).map(|next| (c, next))) };
            if let Some((previous, next)) = pair && !contains(next, at) {
                self.video.cursor = start(next) + (at - start(previous)).min((duration(next) - 1).max(0));
                self.video.reveal_cursor(fps(seq));
            }
        }
        let editing = self.video.save.pending.contains(&target) || self.composing_property();
        self.with_property_target(&mut target, |this| {
            if ai(t) && let Some(lane) = owner(seq, id(t)) { this.rebase_properties(lane, fps(seq), editing, cx); }
            this.rebase_properties(t, fps(seq), editing, cx);
            for group in ["shots", "frames", "cues", "clips"] {
                for item in rows(&t[group]) { this.rebase_properties(item, fps(seq), editing, cx); }
            }
        });
    }

    // Advance the baseline, not the input entity. A newer keystroke or an IME
    // composition belongs to the next write. A snapped frame count can rebind.
    fn rebase_properties(&mut self, item: &Value, rate: f64, editing: bool, cx: &App) {
        let prefix = self.prop_prefix(item);
        for (key, original) in self.video.originals.range_mut(prefix.clone()..).take_while(|(k, _)| k.starts_with(&prefix)) {
            let next = Self::prop_text(item, &key[prefix.len()..], rate);
            if *original == next { continue; }
            let same = self.fields.get(key).is_some_and(|f| f.read(cx).value().as_ref() == next)
                || self.bodies.get(key).is_some_and(|f| f.read(cx).value().as_ref() == next);
            if same || editing { *original = next; }
        }
        if let Some(state) = self.form.get_mut(&prefix) {
            state["source"] = director::settings(if ai(item) { &item["director"] } else { item });
        }
        for (group, fields) in [("fx", &["animation","effects","denoise"][..]), ("color", &["grade","mask","key","blend"][..])] {
            if let Some(state) = self.form.get_mut(format!("{group}:{prefix}")) {
                for &key in fields { state["source"][key] = item[key].clone(); }
            }
        }
        if let Some(state) = self.form.get_mut(format!("transition:{prefix}")) {
            state["source"] = item["transition"].clone();
        }
        if let Some(state) = self.form.get_mut(format!("retime:{prefix}")) && state["draft"].is_array() {
            let points = retime::points(item);
            if rows(&state["draft"]).iter().map(|p| &p["at"]).eq(points.iter().map(|p| &p["at"])) {
                state["source"] = Value::Array(points);
            }
        }
    }
}
