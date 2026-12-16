//! Compose the status header and the activity drawer in the measured Composer.

use super::*;

impl RouteView {
    fn scroll_for_page(&mut self, page: DrawerPage) -> &SmoothScrollHandle {
        match page {
            DrawerPage::Model | DrawerPage::Thinking => &self.command_scroll,
            DrawerPage::Queue => &self.queue_scroll,
            DrawerPage::Activity => self.activity_scroll.get_or_insert_with(|| SmoothScrollHandle::new(self.detail.clone())),
        }
    }
}

impl ChatView {
    #[cfg(test)]
    pub(crate) fn drawer_scroll(&mut self, page: DrawerPage) -> ScrollHandle {
        self.view().scroll_for_page(page).native()
    }

    /// Non-picker commands and slash completions retain their own content.
    pub(crate) fn drawer_page(&self, cx: &App) -> Option<DrawerPage> {
        if self.backend.is_none() || self.slash_detail_requested() { return None; }
        if self.command_drawer_present(cx) {
            let panel = self.queue_slot.as_ref()?;
            return panel.read(cx).model_search(&self.route).map(|search| search.kind.into());
        }
        Some(if self.detail_page() == DetailPage::Queue { DrawerPage::Queue } else { DrawerPage::Activity })
    }

    pub(super) fn backend_activity_body(&mut self, shown: bool, enabled: bool, forced: bool, cx: &mut App) -> Entity<BackendActivityBody> {
        let backend = self.backend.as_ref().filter(|_| shown);
        let snapshot = BackendActivityBody {
            activities: backend.map(|backend| backend.activities.clone()),
            status_label: backend.map(|backend| backend.status_label.clone()),
            owner: self.activity_owner.clone(),
            states: self.tool_groups.clone(),
            summaries: self.reasoning_summaries.clone(),
            atlas: self.activity_image_atlas.clone(),
            user_key: self.history_viewport.borrow().displayed_user(),
            generation: self.activity_generation, enabled, forced,
        };
        if let Some(entity) = &self.activity_body {
            entity.update(cx, |body, _| *body = snapshot);
            entity.clone()
        } else {
            self.activity_body.insert(cx.new(|_| snapshot)).clone()
        }
    }

    pub fn render(
        &mut self,
        frame: &ChatGlassFrame,
        forced: bool,
        blocked: bool,
        space: StatusSpace,
        header_effects: bool,
        drawer_effects: bool,
        window: &mut Window, cx: &mut App,
        pointer: impl Fn(StatusPointer, &mut Window, &mut App) + 'static,
        press: impl Fn(StatusAction, &MouseDownEvent, &mut Window, &mut App) + 'static,
        activate: impl Fn(StatusAction, &ClickEvent, &mut Window, &mut App) + 'static,
        completion: Option<CompletionDetail>,
    ) -> Div {
        let quiet = self.quiet_status;
        let ui_lights = self.ui_lights_enabled();
        let band = space.run_band;
        let backend = self.backend.as_ref().map(|backend| {
            (backend.status_label(), backend.busy, backend.activities.len())
        });
        let queue_slot = self.queue_slot.clone().filter(|_| backend.is_some() && !self.bot_mode);
        let completing = completion.is_some();
        let command = !completing && self.command_drawer_present(cx);
        let page = if completing { None } else { self.drawer_page(cx) };
        let queue_present = queue_slot.as_ref().is_some_and(|slot| QueueDrawer::present(slot, cx));
        let queue_summary = queue_slot.as_ref().and_then(|slot| QueueDrawer::summary(slot, cx));
        let has_activity = backend.as_ref().is_none_or(|(_, _, len)| *len != 0);
        let can_disclose = Self::status_action_fits(space, StatusAction::Detail);
        let queue_selected = page == Some(DrawerPage::Queue);
        let activity_selected = page == Some(DrawerPage::Activity);
        let activity_visible = can_disclose && self.view().disclosure.amount > 0. && (activity_selected
            || page.zip(queue_slot.as_ref()).is_some_and(|(page, panel)|
                panel.read(cx).picker_presentation.outgoing(page, DrawerPage::Activity).is_some()));
        let page_enabled = !blocked && drawer_effects && can_disclose && self.view().disclosure.open && self.view().disclosure.amount == 1.;
        let activity_body = self.backend_activity_body(activity_visible, page_enabled && activity_selected, forced, cx);
        let bot = self.bot_mode;
        let immediate = self.status_immediate;
        let sample = Sample::for_route(bot, &self.route);
        let hover = self.hover.clone();
        let press = Rc::new(press);
        let activate = Rc::new(activate);
        let button = |id: ElementId, action, enabled: bool| {
            let press = press.clone();
            let activate = activate.clone();
            // Keep the shared Composer glass exposed and its text focus visible.
            Button::new(id).disabled(!enabled).tab_stop(enabled).border_0()
                .when(enabled, |b| b.cursor_pointer()
                    .capture_any_mouse_down(move |event, window, cx| press(action, event, window, cx)))
                .focus_visible(|s| s.border_0().underline())
                .on_click(move |event, window, cx| activate(action, event, window, cx))
        };
        let picker = matches!(page, Some(DrawerPage::Model | DrawerPage::Thinking));
        let expanded = self.view().disclosure.open && can_disclose;
        let context = self.session_controls.as_ref().map(|c| (c.context, c.palette));
        let session_row = self.session_controls.as_ref().map(|controls| {
            let active_picker = queue_slot.as_ref().filter(|_| picker && expanded && Self::picker_has_room(space))
                .and_then(|panel| panel.read(cx).model_search(&self.route))
                .map(|search| match search.kind {
                    crate::backend_models::ModelSearchKind::Model => SessionControl::Model,
                    crate::backend_models::ModelSearchKind::Thinking => SessionControl::Thinking,
                });
            let owner = self.activity_owner.clone();
            let without_picker;
            let controls = if Self::picker_has_room(space) { controls } else {
                without_picker = SessionControls { can_model: false, can_think: false, ..controls.clone() };
                &without_picker
            };
            session_status_controls::row(controls, &self.session_generation, &self.session_feedback, active_picker,
                !blocked && header_effects && owner.is_some() && gpui_base::active_focus_trap(window, cx).is_none(),
                forced, immediate, frame.status_lamps(forced, blocked || !header_effects, !ui_lights),
                &button, move |action, over, window, cx| {
                    if let Some(owner) = &owner {
                        let _ = owner.update(cx, |this, cx| this.status_control_hover(action, over, window, cx));
                    }
                })
        });
        let command_owner = self.activity_owner.clone();
        let (wheel_listener, wheel_witness) = crate::controls::wheel_boundary(self.history_scroll_handoff());
        // The header stays in the hit area from the first frame of opening,
        // before the clipped drawer's mutation buttons can take input.
        let view = self.view();
        if (!activity_selected || !page_enabled) && let Some(scroll) = &view.activity_scroll { scroll.cancel(); }
        if !queue_selected || !page_enabled { view.queue_scroll.cancel(); }
        let amount = if can_disclose { view.disclosure.amount } else { 0. };
        let selected = backend.is_none() && !bot && view.selected_record.is_some() && amount > 0.;
        let interactive = !blocked && expanded && amount == 1.;
        let header_height = space.header;
        let shape = ComposerShape::new(header_height);
        let detail_height = space.detail * amount;
        let state = &view.status;
        let wave_active = ui_lights && !quiet && backend.is_none() && view.wave_active(bot);
        let lamps = frame.status_lamps(forced, blocked || !header_effects, !wave_active);
        let pointer = (header_effects && !forced && !blocked && wave_active)
            .then(|| -> status_hover::PointerListener { Rc::new(pointer) });
        let backend_status = backend.is_some();
        let (track, count, detail_label, description) = if let Some(completion) = &completion {
            (div().flex_1().min_w_0().px(px(6.)).truncate().text_size(px(15.))
                .text_color(ink(forced, 0xf1e9df)).child(completion.label),
                String::new(), format!("收起{}", completion.label), "")
        } else if let Some((label, busy, _)) = backend {
            let count = String::new();
            let mut detail = if !can_disclose { "放大窗口可查看详情" } else if expanded { "收起详情" } else { "展开详情" }.to_owned();
            if !label.is_empty() { detail.push_str(&format!("，{label}")); }
            if let Some(queue) = &queue_summary { detail.push_str(&format!("，{queue}")); }
            (div().flex_1().min_w_0().truncate().text_size(px(if quiet { 19. } else { 15. }))
                .when(busy, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                .text_color(ink(forced, if busy { ACCENT } else { FOREGROUND })), count, detail, "")
        } else if bot {
            let (source, receipt, description) = status_copy(state, sample);
            let receipt_labels = [source];
            let labels = if receipt { &receipt_labels[..] } else { BOT_STAGES };
            let active = if receipt { 0 } else { state.stage };
            let count = if receipt { "回执".to_owned() } else { format!("{}/{}", active + 1, labels.len()) };
            let mut label = format!("{source}，{count} {}，{}详情", labels[active], if expanded { "收起" } else { "展开" });
            if state.replay.is_some() && !immediate { label.push_str("，回放中"); }
            if expanded && space.detail < 36. { label.push_str(&format!("：{description}")); }
            let track = if quiet {
                div().flex_1().min_w_0().flex().items_center().justify_center().gap(px(18.))
                    .overflow_hidden().text_size(px(19.))
                    .children(labels.iter().enumerate().map(|(index, label)| div().min_w_0().truncate()
                        .text_color(ink(forced, if index == active { FOREGROUND } else { MUTED }))
                        .when(index == active, |d| d.font_weight(gpui::FontWeight::SEMIBOLD)).child(*label)))
            } else {
                let wave = state.wave_frame(BOT_STAGES.len());
                let wave = if ui_lights { wave } else { wave.marker_only() };
                stage_track(labels, active, wave, forced, header_height, lamps, hover, pointer)
            };
            (track, count, label, description)
        } else {
            let headline = "";
            let count = format!("工具记录 {}", view.activity.records().len());
            let label = if can_disclose {
                format!("{headline}，{}{count}", if expanded { "收起" } else { "展开" })
            } else { format!("{headline}，{count}，放大窗口可查看记录") };
            let track = if wave_active {
                stage_track(&[headline], 0, state.wave.frame(0, 1), forced, header_height, lamps, hover, pointer)
            } else {
                div().flex_1().min_w_0().px(px(6.)).truncate().text_size(px(if quiet { 19. } else { 15. }))
                    .text_color(ink(forced, FOREGROUND)).child(headline)
            };
            (track, count, label, "")
        };
        let replay_label = if immediate { "本地步进" } else { "本地回放" };
        let toggle = button("chat-status-toggle".into(), StatusAction::Detail, !blocked && can_disclose)
            .track_focus(view.toggle_focus.get_or_insert_with(|| cx.focus_handle()))
            .h_full().rounded(px(6.)).flex().items_center()
            .aria_expanded(expanded).accessibility_label(detail_label);
        let chevron = div().w(px(13.)).h(px(13.)).flex().items_center().justify_center()
            .child(canvas(|_, _, _| (), move |bounds, _, window, _| paint_icon(ControlIcon::ChevronDown,
                bounds, std::f32::consts::PI * amount, [1.; 2], window)).size(px(13.)));
        let count = (!backend_status && !completing && !selected && (command || has_activity)).then(|| div().w(px(if bot { 27. } else if quiet { 110. } else { 80. }))
            .max_w(gpui::relative(if bot { 0.23 } else { 0.34 }))
            .truncate().text_center().text_color(ink(forced, MUTED)).child(count));
        let controls = div().h_full().flex_1().min_w_0().flex().items_center().gap(px(2.)).overflow_hidden();
        let queue_button = context.filter(|_| queue_slot.is_some()).map(|(_, palette)| {
            let enabled = !blocked && can_disclose && (!command || picker);
            let id: ElementId = "chat-queue-toggle".into();
            let selected = queue_selected && expanded;
            let color = if forced { 0xffffff } else if selected || queue_present { crate::theme::SIGNAL_ORANGE } else { crate::theme::WHITE };
            let glyph = session_status_controls::queue_icon(rgb(color));
            let b = button(id.clone(), StatusAction::Queue, enabled).aria_expanded(selected)
                .accessibility_label(queue_summary.clone().unwrap_or_else(|| "消息队列".into()))
                .w(px(36.)).h(px(30.)).flex_none().flex().items_center().justify_center().rounded(px(12.)).child(glyph);
            let (b, lift) = crate::p4_models::panel_style::feedback(b, id, 0, enabled, palette, window, cx);
            session_status_controls::face(b, 12., lift, true, forced, immediate)
        });
        let controls = if backend_status {
            // Let the metadata clip inside its own lane before it can crowd
            // the real pointer/keyboard target at the end of the header.
            controls.child(div().h_full().flex_1().min_w_0().flex().justify_center().overflow_hidden()
                .child(div().h_full().flex_1().min_w_0().flex().items_center().gap(px(2.)).overflow_hidden()
                .when(quiet, |lane| lane.max_w(px(session_status_controls::ROW_WIDTH + 220.)))
                .children(session_row).children(queue_button)
                .when_some(context, |d, (usage, palette)| d.child(usage.meter(
                    if forced { crate::theme::NativePalette::Contrast } else { palette }, true)))
                .when(wave_active, |d| d.child(track)).children(count)))
                .child(toggle.w(px(32.)).max_w(gpui::relative(1.)).min_w_0().px(px(0.)).flex_shrink_0().justify_center()
                    .focus_visible(|s| s.border_1().border_color(rgb(0xffffff)))
                    .child(chevron.flex_none().max_w(gpui::relative(1.))))
        } else {
            controls.children(session_row).child(toggle.flex_1().min_w_0().gap(px(3.)).overflow_hidden().child(track)
                .children(count).child(chevron.max_w(gpui::relative(0.37))))
        };
        let spacer = || if quiet { div().w(px(16.)).flex_none() } else { cap_spacer(&shape) };
        let strip = status_strip(header_height).when(band > 0., |d| d.h(px(header_height - band)))
            .when(quiet, |d| d.text_size(px(17.)).line_height(px(22.)))
            .child(spacer()).child(controls
            .when(selected && !completing, |d| d.child(session_activity_view::back(interactive, forced, &button)
                .track_focus(view.focus.back_handle(cx)).self_center().w(px(78.)).max_w(gpui::relative(0.34)).h_full()))
            .when(bot && state.replay_allowed(), |d| d.child(button("chat-status-replay".into(), StatusAction::Replay, !blocked)
                .w(px(if quiet { 86. } else { 56. })).max_w(gpui::relative(0.38)).min_w(px(0.)).flex_shrink_0().h_full().rounded(px(6.))
                .text_color(ink(forced, FOREGROUND)).accessibility_label(replay_label)
                .child(div().w_full().truncate().text_center().child(replay_label)))))
            .child(spacer());
        let header = div().w_full().h(px(header_height)).flex_none().flex().items_center()
            .pt(px(band)).child(strip);
        // The parent owns the only glass and forced-colors outline. Keep the
        // header whole if transient editor growth consumes the detail's space.
        let mut status = div().relative().w_full().h(px(header_height + detail_height)).min_h(px(header_height))
            .flex_shrink_1().flex().flex_col().child(wheel_listener).child(header);
        if detail_height > 0. {
            let viewport_height = (space.detail - CAP_CLEARANCE).max(0.);
            let queue = |interactive| div().w_full().child(div().id("composer-status-queue-slot").w_full().flex_none()
                .children(queue_slot.as_ref().filter(|_| queue_present).map(|panel|
                    QueueDrawer { panel: panel.clone(), interactive })));
            let activity = || div().w_full().child(activity_body.clone());
            let body = if completing {
                div()
            } else if let Some(panel) = queue_slot.as_ref().filter(|_| command) {
                // Give command options the whole scroll lane; keep the activity
                // offset intact for when the command surface closes.
                div().w_full().min_w_0().flex_none()
                    .when(page_enabled, |body| body.capture_any_mouse_down(move |event, window, cx| {
                        if event.button != gpui::MouseButton::Left { return; }
                        // Preserve editor focus; check preedit before mouse-down can end it.
                        let admitted = command_owner.as_ref().is_some_and(|owner| owner.update(cx, |view, cx| {
                            view.command_drawer_press(window, cx)
                        }).unwrap_or(false));
                        window.prevent_default();
                        if !admitted { cx.stop_propagation(); }
                    }))
                    .child(CommandDrawer { panel: panel.clone(), interactive: page_enabled, viewport_height })
            } else if queue_selected {
                queue(page_enabled)
            } else if backend_status {
                activity()
            } else if bot {
                div().w_full().flex_shrink_0().px(px(4.)).py(px(6.)).text_size(px(16.)).line_height(px(24.))
                    .text_color(ink(forced, FOREGROUND)).child(description)
            } else { session_activity_view::body(&view.activity, view.selected_record, interactive, forced, button,
                &mut view.focus, &view.detail, space.detail - CAP_CLEARANCE, window, cx) };
            // Each destination keeps its own scroll position. Passive pages
            // only contribute paint at the previously displayed vertical offset.
            let scroll_body = if let Some(completion) = completion {
                completion.panel.into_any_element()
            } else if let Some(page) = page {
                let panel = queue_slot.as_ref().map(|panel| panel.read(cx));
                let local;
                let presentation = if let Some(panel) = panel { &panel.picker_presentation } else {
                    local = DrawerPresentation::default();
                    &local
                };
                let wheel = view.scroll_for_page(page).clone();
                wheel.set_animation_enabled(page_enabled && !immediate && !forced && page != DrawerPage::Thinking);
                presentation.viewport(page, &wheel, body, page_enabled, |old| match old {
                    DrawerPage::Model | DrawerPage::Thinking => panel?.picker_copy(old, viewport_height),
                    DrawerPage::Activity => Some((view.detail.offset().y, activity())),
                    DrawerPage::Queue => Some((view.queue_scroll.native().offset().y, queue(false))),
                }).into_any_element()
            } else {
                let (scroll_id, scroll) = if command {
                    ("chat-command-detail", &view.command_scroll.native())
                } else if !bot && view.selected_record.is_some() {
                    ("session-record-detail", &view.record_scroll)
                } else { ("chat-detail", &view.detail) };
                scroll_region(scroll_id, scroll, !interactive || command && !drawer_effects, body)
                    .flex_1().min_w_0().min_h(px(0.)).into_any_element()
            };
            let detail = div().absolute().left_0().right_0().bottom(px(CAP_CLEARANCE))
                .h(px(viewport_height)).flex().opacity(amount)
                .when(page.is_some(), |detail| detail.occlude())
                .child(spacer()).child(scroll_body).child(spacer());
            status = status.child(div().relative().w_full().min_h(px(0.)).flex_1().overflow_hidden().child(detail));
        }
        if backend_status && !activity_visible {
            status = status.child(div().absolute().w(px(0.)).h(px(0.)).child(activity_body));
        }
        status.child(wheel_witness)
    }
}
