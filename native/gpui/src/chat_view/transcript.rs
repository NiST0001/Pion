//! Build the transcript, navigation rail and scroll handoff for the current route.

use super::*;

impl ChatView {
    #[cfg(test)]
    pub(crate) fn history_scroll_for_test(&self) -> Option<ScrollHandle> {
        self.backend_scroll.get(&(self.bot_mode, self.route.clone())).map(|scroll| scroll.handle.clone())
    }

    #[cfg(test)]
    pub(crate) fn present_history_layout_for_test(&mut self) {
        // Admit synthetic layout/paint only; platform visibility still controls
        // reading receipts, user input and actual preload ownership.
        self.history_viewport.borrow_mut().synthetic_layout = true;
    }

    #[cfg(test)]
    pub(crate) fn transcript(&mut self, frame: &ChatGlassFrame, forced: bool, blocked: bool,
        link_owner: gpui::WeakEntity<crate::composer_view::MainView>,
    ) -> Div {
        self.transcript_with_clearance(frame, forced, blocked, link_owner, None, None)
    }

    #[cfg(test)]
    pub(crate) fn sample_history_scroll(&mut self) -> ScrollHandle { self.view().transcript.clone() }

    /// The floating parent writes its bottom clearance before requesting the
    /// transcript's layout. Inline callers use zero or `None`. The editor
    /// adapter belongs to this pane's mounted Composer, even in inline layout.
    #[cfg(test)]
    pub(crate) fn transcript_with_clearance(&mut self, frame: &ChatGlassFrame, forced: bool, blocked: bool,
        link_owner: gpui::WeakEntity<crate::composer_view::MainView>, clearance: Option<Rc<Cell<Pixels>>>,
        editor_wheel: Option<SmoothScrollHandle>,
    ) -> Div {
        self.transcript_impl(frame, forced, blocked, link_owner, clearance, editor_wheel, None, px(0.))
    }

    /// Reads this pane's same-frame Composer clip top in window logical pixels,
    /// after parent prepaint has measured both siblings. `None` from the reader
    /// withholds the new turn sample. Top inset scrolls; clearance owns the tail.
    pub(crate) fn transcript_with_composer_top(&mut self, frame: &ChatGlassFrame, forced: bool, blocked: bool,
        link_owner: gpui::WeakEntity<crate::composer_view::MainView>, clearance: Option<Rc<Cell<Pixels>>>,
        editor_wheel: Option<SmoothScrollHandle>, composer_top: Rc<dyn Fn() -> Option<Pixels>>, top_inset: Pixels,
    ) -> Div {
        self.transcript_impl(frame, forced, blocked, link_owner, clearance, editor_wheel, Some(composer_top), top_inset)
    }

    pub(super) fn transcript_impl(&mut self, frame: &ChatGlassFrame, forced: bool, blocked: bool,
        link_owner: gpui::WeakEntity<crate::composer_view::MainView>, clearance: Option<Rc<Cell<Pixels>>>,
        editor_wheel: Option<SmoothScrollHandle>, composer_top: Option<Rc<dyn Fn() -> Option<Pixels>>>, top_inset: Pixels,
    ) -> Div {
        let oneiron = self.quiet_status && !self.bot_mode;
        if blocked { self.set_activity_turn(None); }
        if let Some(backend) = &self.backend {
            let mut transcript = div().w_full().min_w_0().flex_1().min_h(px(0.)).flex().flex_col().overflow_hidden();
            let notice = backend.notice().map(|(notice, hint)| {
                let spacing = px(if oneiron { 28. } else { 8. });
                div().flex_none().px(px(12.)).pt(spacing + top_inset).pb(spacing)
                    .flex().flex_col().gap(px(10.))
                    .text_size(px(if oneiron { 24. } else { 14. }))
                    .line_height(px(if oneiron { 34. } else { 22. }))
                    .text_color(ink(forced, if oneiron { 0xf2e8dc } else { MUTED })).child(notice)
                    .when(oneiron, |d| d.child(div().text_size(px(16.)).line_height(px(26.))
                        .text_color(ink(forced, MUTED)).child(hint)))
            });
            let (generation, scope) = {
                let mut viewport = self.history_viewport.borrow_mut();
                if blocked {
                    viewport.jump_motion = None;
                    viewport.placement = None;
                    viewport.merge_placement = None;
                    viewport.reading_placement = None;
                    viewport.input_enabled = false;
                    viewport.measuring_visible = false;
                    viewport.rail_visible = false;
                    viewport.touch_pan = false;
                    viewport.wheel_to_bottom = false;
                    viewport.latest_page = false;
                    viewport.pending_bottom_input = None;
                    viewport.retire_edge();
                }
                (viewport.invalidate(), viewport.gesture.scope)
            };
            let selection = if !blocked && backend.history == BackendHistory::Ready && !backend.rows.is_empty() {
                self.history_focus.clone().map(|focus| {
                    let owner = link_owner.clone();
                    let selection = self.transcript_selection.get_or_insert_with(|| TranscriptSelection::new(
                        gpui_base::TextSelectionScopeId::new(), focus, || false,
                        Rc::new(move |window, cx| owner.update(cx, |view, cx| view.backend_draft_has_preedit(window, cx)).unwrap_or(true)),
                    ));
                    let viewport = self.history_viewport.clone();
                    let mut frame = selection.for_frame(move || {
                        let viewport = viewport.borrow();
                        viewport.generation == generation && viewport.input_enabled
                    });
                    frame.marks = self.keyword.as_ref().map(|search| search.marks.clone());
                    frame
                })
            } else {
                self.transcript_selection = None;
                None
            };
            if backend.rows.is_empty() {
                // Avoid clamping a saved offset against an empty scroll extent.
                if !self.history_image_atlas.borrow().is_empty() {
                    let atlas = self.history_image_atlas.clone();
                    transcript = transcript.child(canvas(move |_, window, _| {
                        for (_, image) in atlas.take() { let _ = window.drop_image(image); }
                    }, |_, _, _, _| {}).absolute().inset_0());
                }
                // Keep the real measured scroll/input region for Ready
                // physical windows whose entries all live in status.
            }
            let scroll = self.backend_scroll.entry((self.bot_mode, self.route.clone())).or_default();
            let messages = BackendHistoryRows {
                show_metadata: self.history_viewport.borrow().show_metadata,
                rows: backend.rows.clone(),
                merge_index: backend.merge_index.clone(),
                notes: backend.notes.clone(),
                entities: scroll.entities.clone(),
                image_atlas: self.history_image_atlas.clone(),
                turn_cards: self.turn_cards.clone(),
                frame: frame.clone(),
                forced,
                scroll: scroll.clone(),
                viewport: self.history_viewport.clone(),
                generation,
                blocked,
                ready: backend.history == BackendHistory::Ready,
                context_preview: backend.reading.as_ref().is_some_and(|reading| reading.preview),
                markdown_motion: self.markdown_motion,
                markdown_now: self.markdown_now,
                markdown_ticking: self.markdown_ticking,
                markdown_receipts: self.markdown_receipts.clone(),
                links: self.markdown_links.clone(),
                image_root: self.session_controls.as_ref().map(|c| c.project.clone().into()).unwrap_or_default(),
                row_actions: !self.bot_mode,
                oneiron,
                clearance,
                top_inset,
                composer_top,
                selection: selection.clone(),
                link_owner: link_owner.clone(),
            };
            if blocked || forced || self.status_immediate { scroll.smooth.set_animation_enabled(false); }
            let input = HistoryScrollInput { handle: scroll.handle.clone(), smooth: scroll.smooth.clone(),
                owner: link_owner, viewport: self.history_viewport.clone(), editor_wheel,
                scope, focus: self.history_focus.clone(), focus_color: ink(forced, ACCENT), selection, top_inset };
            // The navigation gutter is reserved independently of index arrival.
            let messages = history_rail::transcript_column(messages);
            let messages = if top_inset > px(0.) && backend.rows.is_empty() {
                // Keep the top inset in the scroller even without a notice.
                // A real notice spans the full width, outside the rail gutter.
                div().w_full().flex_shrink_0().flex().flex_col()
                    .when(notice.is_none(), |d| d.pt(top_inset)).children(notice).child(messages)
            } else {
                transcript = transcript.children(notice);
                messages
            };
            let caption = self.keyword.as_ref().and_then(keyword::Search::caption);
            return transcript.relative().child(crate::controls::content_glass::transcript(
                scroll_region_with_reading("backend-chat-history", &scroll.handle, blocked, messages, Some(input))
                    .flex_1().min_h(px(0.))))
                .when_some(caption, |body, text| body.child(div().absolute().top(top_inset + px(4.)).right(px(16.))
                    .text_size(px(14.)).text_color(ink(forced, 0xffbd65)).child(text)));
        }
        if !self.bot_mode && (self.route.is_empty() || local_draft_id(false, &self.route).is_some()) {
            let empty = div().w_full().min_h_0().when(oneiron, |d| d.px(px(16.)))
                .pt(top_inset + px(if oneiron { 26. } else { 0. }))
                .when(oneiron, |d| d.child(diagnostic_transcript_heading(forced)));
            return if top_inset > px(0.) {
                scroll_region("chat-history", &self.view().transcript, blocked, empty.flex_none()).flex_1().min_h_0()
            } else { empty.flex_1() };
        }
        let bot = self.bot_mode;
        let sample = Sample::for_route(bot, &self.route);
        let view = self.view();
        let mut messages = div().w_full().flex_shrink_0().flex().flex_col().gap(px(if oneiron { 26. } else { 18. }))
            .pt(top_inset + px(if oneiron { 26. } else { 18. })).pr(px(12.))
            .when(oneiron, |d| d.pl(px(16.)));
        // Bot retains its local sample inside either shell. The diagnostics
        // notice belongs only to the ordinary non-backend transcript.
        messages = if bot {
            messages.child(div().text_size(px(14.)).text_color(ink(forced, MUTED)).child("本地对话示例"))
        } else { messages.child(diagnostic_transcript_heading(forced)) };
        for (index, (user, text)) in [(true, sample.prompt), (false, sample.reply),
            (true, sample.follow_up), (false, sample.closing)].into_iter().enumerate() {
            if !text.is_empty() {
                messages = messages.child(message(index, user, text, frame, forced, oneiron));
            }
        }
        let messages = SampleTranscriptContent { messages, clearance };
        scroll_region("chat-history", &view.transcript, blocked, history_rail::transcript_column(messages)).flex_1().min_h(px(0.))
    }

    pub(crate) fn history_preview_glass(&self) -> OverlayGlass { self.history_preview_glass.clone() }

    pub(crate) fn history_preview_allowed(&self) -> Rc<Cell<bool>> { self.history_rail_state.borrow().preview_allowed() }

    pub(crate) fn reserves_history_navigation(&self) -> bool { self.backend.is_some() && !self.bot_mode }

    /// Mount as a pane sibling of the transcript and Composer, not inside the
    /// reading viewport. Its fixed gutter is upstream of the Composer lane.
    pub(crate) fn history_navigation(&self, frame: &ChatGlassFrame, forced: bool, blocked: bool,
        owner: gpui::WeakEntity<crate::composer_view::MainView>,
    ) -> Option<history_rail::Rail> {
        self.history_rail_state.borrow_mut().bind_preview_glass(self.history_preview_glass.clone());
        let viewport = self.history_viewport.clone();
        let state = viewport.borrow();
        let ready = !blocked && self.backend.as_ref().is_some_and(|b| b.history == BackendHistory::Ready);
        let Some(projection) = self.history_rail.as_ref().filter(|p|
            ready && p.index.landmarks.len() >= 2 && state.selection == Some(p.selection)) else {
            self.history_rail_state.borrow_mut().reset();
            return None;
        };
        let (selection, scope) = (projection.selection, state.gesture.scope);
        drop(state);
        let route = self.route.clone();
        Some(history_rail::Rail { projection: projection.clone(), state: self.history_rail_state.clone(), forced,
            frame: frame.clone(), gesture: Rc::new(move |window, cx| {
                let state = viewport.borrow();
                // The button identifies an indexed SDK user, not a pixel in the body.
                // Accept the intent during remeasurement; placement still needs an exact, visible target.
                if state.selection != Some(selection) || state.gesture.scope != scope || state.edge_pending { return None; }
                let gesture = state.gesture;
                drop(state);
                owner.update(cx, |view, cx| {
                    (view.history_reading_gesture(&route) == Some(gesture)
                        && !view.backend_draft_has_preedit(window, cx)).then_some(gesture)
                }).ok().flatten()
            }),
        })
    }

    pub(crate) fn history_scroll_handoff(&self) -> impl Fn() + use<> {
        let viewport = self.history_viewport.clone();
        let smooth = self.backend_scroll.get(&(self.bot_mode, self.route.clone())).map(|s| s.smooth.clone());
        let scope = viewport.borrow().gesture.scope;
        move || {
            if let Some(smooth) = &smooth { retire_history_wheel(&viewport, smooth, scope); }
        }
    }
}
