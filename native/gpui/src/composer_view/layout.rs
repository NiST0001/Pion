//! Lay out the shared chat pane and the sliding Composer subtree.

use super::*;

#[cfg(all(test, target_os = "linux"))]
mod tests;

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.layout_page(self.status_window_visible(window), window, cx)
    }
}

impl MainView {
    pub(super) fn layout_page(&mut self, presented: bool, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        // Only this frame's shell prepaint can supply the rail reference.
        *self.bounds.borrow_mut() = None;
        let topbar_inset = self.topbar_inset;
        let content_height = self.content_height(window);
        let chat_visible = self.chat_visible() && presented;
        if !presented { self.retire_corner_focus(); }
        let transcript_visible = chat_visible && !self.oneiron_home;
        if transcript_visible && self.chat.advance_keyword() { window.request_animation_frame(); }
        let picker = self.model_picker_requested(cx);
        let space = chat_visible.then(|| status_header_height(content_height)).flatten()
            .map(|h| self.status_space_with_picker(content_height, h, window, picker));
        let header = space.map(|(header, _)| header);
        let space = space.map(|(_, space)| space);
        let picker_room = space.is_some_and(ChatView::picker_has_room);
        if std::mem::replace(&mut self.had_picker_room, picker_room) && !picker_room {
            self.chat.retire_session_picker_buttons();
            if let Some((_, StatusAction::Session(control, generation), _)) = self.status_press
                && self.chat.session_request(control, generation).is_none() { self.status_press = None; }
        }
        let room = if picker { picker_room } else { space.is_some_and(ChatView::drawer_has_room) };
        let lost_room = std::mem::replace(&mut self.had_drawer_room, room) && !room;
        let lost_header = std::mem::replace(&mut self.had_header, header.is_some()) && header.is_none();
        if lost_room || lost_header {
            self.chat.suspend_activity();
            self.chat.retire_drawer_focus(true, window, cx);
            self.status_press = None;
            self.chat_scope = self.chat_scope.wrapping_add(1);
        }
        self.update_composer(window, cx);
        self.sync_model_search(window, cx);
        let draining_search = self.composer.read(cx).search_draining();
        let space = space.map(|mut space| {
            if draining_search { space.detail = 0.; }
            else if self.model_picker_requested(cx) && self.model_search_current(cx) { space.detail = space.picker_detail; }
            space
        });
        let completion = if chat_visible { self.slash_detail(window, cx) } else { None };
        let completing = completion.is_some();
        if self.chat.set_slash_detail(completing) {
            self.chat_scope = self.chat_scope.wrapping_add(1);
            self.status_press = None;
            if completing { self.chat.retire_drawer_focus(false, window, cx); }
            window.request_animation_frame();
        }
        let command_input = self.command_drawer_current(window, cx);
        if std::mem::replace(&mut self.command_input, command_input) && !command_input {
            if self.model_search_current(cx) { self.pause_model_picker_input(cx); }
            else { self.chat.retire_drawer_actions(cx); }
        }
        // A publication can arrive between host ticks. Adopt its target at
        // the last host timestamp and use the same clock for later frames.
        if self.advance_model_picker(window, cx).1 { window.request_animation_frame(); }
        let show_child = self.child.is_some() && self.chat_tab == CHAT_TAB && !self.settings && presented;
        let collect = (chat_visible || show_child) && !self.forced_colors;
        let frame = ChatGlassFrame::reusing(collect, &self.chat_scratch);
        // Register sender lamps into this tree's scratch snapshot. ChatGlassFrame
        // clears it before child prepaint and publishes it with the other lights.
        let sender_scratch = (collect && self.oneiron && !self.corner_host_blocked && !self.composer_hidden())
            .then(|| self.chat_scratch.clone());
        self.composer.update(cx, |view, _| {
            view.sender_scratch = sender_scratch;
            if view.sender_scratch.is_none() { view.retire_sender_hover(); }
        });
        let content = div().relative().h_full().flex_1().min_h(px(0.)).min_w(px(0.)).flex().flex_col().items_center()
            .overflow_hidden()
            .when_some(self.settings_body.clone(), |d, body| d.child(div().absolute().inset_0().child(body)))
            .when_some(self.settings_preview.clone().filter(|_| self.settings && self.settings_body.is_none()
                && matches!(self.section, Some("通用" | "外观" | "关于"))), |d, body| d.child(div().absolute().inset_0().child(body)))
            .when_some(self.section.filter(|section| self.settings_body.is_none() && !matches!(*section, "通用" | "外观" | "关于"))
                .or_else(|| (!self.settings && self.chat_tab != CHAT_TAB).then_some(self.chat_tab)), |d, section| d.child(div().absolute().left(px(24.)).top(px(24.) + topbar_inset)
                .text_size(px(24.)).text_color(rgb(if self.forced_colors { 0xffffff } else { 0xe8f4f5 })).child(section)))
            .when(self.settings && self.settings_body.is_none() && self.settings_preview.is_none() && self.section == Some("外观"), |d| d.child(div().absolute().left(px(24.)).right(px(0.)).top(px(0.)).bottom(px(0.))
                .text_size(px(16.)).text_color(rgb(if self.forced_colors { 0xffffff } else { 0xc4d5d8 }))
                .child(self.wallpaper_editor.clone())));
        if show_child && let Some(child) = &mut self.child {
            let body = child.render(&frame, self.forced_colors, self.panel_open, self.oneiron, topbar_inset, cx.entity().downgrade());
            return frame.finish(content.child(body), self.chat_frame.clone());
        }
        if !transcript_visible || self.panel_open || self.composer_hidden() { self.chat.retire_history_placement(); }
        if self.composer_hidden() {
            *self.bounds.borrow_mut() = None;
            // A very short pane can clip the search, but its focused IME
            // handler still belongs to the same mounted Textarea until unmark.
            return frame.finish(content.when(draining_search, |content| content.child(
                div().absolute().left_0().right_0().bottom_0().child(self.composer.clone())
            )), self.chat_frame.clone());
        }
        // Reserve the inline header and one complete editing row. The drawer
        // can use the remaining space; the editor never borrows its own height.
        let media_strip = self.media_strip(window, cx);
        let available = content_height - if media_strip.is_some() { media_strip::HEIGHT } else { 0. };
        let budget = ComposerBudget::new(available, header);
        let bottom = budget.bottom;
        // Home stays compact but still grows naturally for multiline drafts and IME.
        let minimum = if self.oneiron { oneiron::EDITOR_HEIGHT } else { COMPOSER_MIN_HEIGHT };
        let maximum = (available - bottom - header.unwrap_or_default() - 100.).max(minimum);
        let custom = self.sizing.editor.filter(|_| !self.oneiron_home && !picker && !draining_search)
            .map(|h| h.clamp(minimum, maximum));
        let (line, padding) = if self.oneiron {
            (self.composer.read(cx).editor.input.read(cx).line_height().unwrap_or(px(36.)).as_f32(), 18.)
        } else {
            (composer_px(24.).as_f32(), composer_px(COMPOSER_ROW_PADDING * 2.).as_f32())
        };
        let rows = budget.rows(line, padding, self.row_limit);
        if self.editor_rows != rows {
            self.editor_rows = rows;
            self.composer.update(cx, |view, cx| {
                view.editor.input.update(cx, |input, cx| input.set_auto_grow(1, rows, cx));
            });
        }
        let shape = ComposerShape::new(header.unwrap_or(0.));
        let interactions = self.backend_panel.as_ref().filter(|_|
            chat_visible && !self.chat.showing_bot() && !self.panel_open)
            .and_then(|panel| panel.read(cx).external_scroll_id(window).map(|id| (panel.clone(), id)));
        self.requests.face.set(None);
        let clearance = (transcript_visible && self.oneiron && !self.forced_colors && !self.panel_open
            && !self.composer_hidden()).then(|| Rc::new(Cell::new(px(0.))));
        let measured_composer = self.bounds.clone();
        let requests = self.requests.face.clone();
        let composer_top: Rc<dyn Fn() -> Option<Pixels>> = Rc::new(move || requests.get()
            .map(|panel| px(panel.surface.y.max(panel.clip[1])))
            .or_else(|| measured_composer.borrow().as_ref().map(|measurement| measurement.clip.top())));
        let transcript = transcript_visible.then(|| self.chat.transcript_with_composer_top(
            &frame, self.forced_colors, self.panel_open, cx.entity().downgrade(), clearance.clone(),
            Some(self.composer.read(cx).editor.scroll.clone()), composer_top, topbar_inset));
        let navigation = if transcript_visible {
            self.chat.history_navigation(&frame, self.forced_colors, self.panel_open, cx.entity().downgrade())
                // The body scrolls behind the topbar; buttons need its uncovered hit area.
                .map(|rail| div().absolute().inset_0().top(topbar_inset)
                    .child(crate::controls::content_glass::transcript(rail)))
        } else { None };
        let reserve_navigation = transcript_visible && self.chat.reserves_history_navigation();
        // Keep the compact editor width local to its shell below.
        let mut column = div().relative().w_full().min_w_0()
            .min_h(px(0.)).flex_1().flex().flex_col().items_center().justify_end();
        let status = if let Some(space) = space {
            let scope = self.chat_scope;
            let active = self.status_window_active(window);
            let header_ready = self.status_header_ready(window, cx);
            let header_effects = active && header_ready;
            let pointer = cx.listener(move |this, event: &StatusPointer, window, cx| {
                if this.chat_scope != scope { return; }
                let admitted = !this.oneiron && !this.forced_colors && window.is_visible() && this.status_effects(window, cx)
                    && gpui_base::active_focus_trap(window, cx).is_none()
                    && (window.is_window_hovered() || matches!(event, StatusPointer::Move(None)));
                if this.chat.status_pointer(event, admitted) { cx.notify(); }
            });
            let press = cx.listener(move |this, (action, event): &(StatusAction, gpui::MouseDownEvent), window, cx| {
                    // Retain editor focus. Guard on press as well as on click:
                    // Wayland can end preedit before delivering mouse-down.
                    window.prevent_default();
                    let session_current = match *action {
                        StatusAction::Session(control, generation) => this.chat.session_request(control, generation).is_some(),
                        _ => true,
                    };
                    let armed = event.button == gpui::MouseButton::Left && session_current
                        && this.status_action_live(scope, *action, window, cx) && this.can_open_settings(window, cx);
                    this.status_press = armed.then_some((scope, *action, event.position));
                    if !armed { cx.stop_propagation(); }
                });
            let activate = cx.listener(move |this, (action, event): &(StatusAction, gpui::ClickEvent), window, cx| {
                    let press = this.status_press.take();
                    if let gpui::ClickEvent::Mouse(click) = event
                        && press != Some((scope, *action, click.down.position)) { return; }
                    if !primary_activation(event) || !this.status_action_live(scope, *action, window, cx)
                        || !this.can_open_settings(window, cx) { return; }
                    match action {
                        StatusAction::Session(control, generation) => {
                            let Some(request) = this.chat.session_request(*control, *generation) else { return; };
                            cx.emit(request);
                        }
                        StatusAction::Detail => this.toggle_status_detail(window, cx),
                        StatusAction::Queue => this.toggle_queue(window, cx),
                        StatusAction::Replay => {
                            let picker = this.picker_status(cx);
                            this.chat.replay_status(picker);
                        }
                        StatusAction::Record(_) | StatusAction::Records => {
                            let key = if let StatusAction::Record(key) = *action { Some(key) } else { None };
                            if !this.chat.activate_record(key, event, window, cx) { return; }
                            this.chat_scope = this.chat_scope.wrapping_add(1);
                        }
                    }
                    cx.notify();
                    window.refresh();
                });
            self.chat.set_activity_owner(cx.entity().downgrade());
            let drawer_effects = header_effects && (!self.chat.command_drawer_present(cx) || command_input);
            let keep_picker_entry = !active && header_ready && gpui_base::active_focus_trap(window, cx).is_none();
            let status = self.chat.with_picker_entry(keep_picker_entry, |chat| {
                chat.render(&frame, self.forced_colors, self.panel_open, space, header_effects, drawer_effects, window, cx,
                    move |event, window, cx| pointer(&event, window, cx),
                    move |action, event, window, cx| press(&(action, event.clone()), window, cx),
                    move |action, event, window, cx| activate(&(action, event.clone()), window, cx), completion)
            });
            // Scope a key held across a route/disclosure change to its original button tree.
            let status = status.id(("chat-status-scope", scope)).on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                let stroke = &event.keystroke;
                let key = stroke.key.as_str();
                if !matches!(key, "up" | "down" | "home" | "end") || stroke.modifiers.modified() || stroke.modifiers.shift
                    || stroke.modifiers.function || event.prefer_character_input || this.chat_scope != scope
                    || !this.status_action_fits(StatusAction::Records, window, cx) || !this.status_effects(window, cx)
                    || cx.has_active_drag() || gpui_base::active_focus_trap(window, cx).is_some()
                    || !this.can_open_settings(window, cx) { return; }
                if this.chat.step_record(key, window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                }
            }));
            Some(status.into_any_element())
        } else { None };
        let draft_row = self.composer.read(cx).model_search.is_none();
        let height = self.editor_height.clone();
        let picker_height = self.picker_row_height.clone();
        let oneiron = self.oneiron;
        let owner = cx.entity_id();
        let row = div().relative().w_full().flex_none().flex().flex_col()
            .children(media_strip)
            .when_some(custom, |row, height| row.min_h(px(height + content_height - available)).justify_center())
            .child(canvas(move |measured, _, cx| {
                // The parked draft retains its last measurement. The picker
                // reserves its own row and never publishes it as draft height.
                let changed = if draft_row {
                    height.replace(measured.size.height) != measured.size.height
                } else {
                    let measurement = Some((oneiron, measured.size.height));
                    picker_height.replace(measurement) != measurement
                };
                if changed { cx.defer(move |cx| cx.notify(owner)); }
            }, |_, _, _, _| {}).absolute().inset_0().size_full())
            .child(self.composer.clone());
        let anchor = self.bounds.clone();
        let shell = if self.oneiron {
            oneiron::shell(anchor.clone(), self.forced_colors, clearance.is_some(), status, row)
        } else { composer_shell(self.bounds.clone(), self.forced_colors, shape, status, row) };
        let resize = space.filter(|_| !self.panel_open && !self.oneiron_home && !draining_search && self.status_window_active(window))
            .map(|space| {
                let expanded = picker || self.chat.persistent_detail_requested() || self.chat.slash_detail_requested();
                let editor = if picker { self.picker_row_height.get().map_or(minimum, |(_, h)| h.as_f32()) }
                    else { self.editor_height.get().as_f32() };
                let (current, min, max) = if expanded { (space.detail, 100., content_height - bottom - space.header - editor) }
                    else { (editor - (content_height - available), minimum, maximum) };
                let indicator = (space.run_band > 0.).then(|| {
                    let (now, immediate) = self.picker_frame;
                    self.run_meter.sample(self.chat.run_activity(), now, immediate, space.run_band)
                });
                self.sizing.handle(expanded, current, min, max.max(min), self.chat_scope, self.forced_colors,
                    indicator, window, cx)
            });
        if resize.is_none() { self.sizing.drag = None; }
        let shell = shell.children(resize);
        let pane_glass = self.pane_height.map(|_| (anchor.clone(), self.composer.read(cx).attachment.clone()));
        let editor_lane = div().w_full().flex_none().flex().justify_center()
            .when(self.oneiron, |lane| lane.w(gpui::relative(oneiron::WIDTH_RATIO)))
            .when(!self.oneiron, |lane| lane.px(px(24.)))
            .child(shell);
        let corner = self.oneiron.then(|| (self.corner_focus.clone(), owner));
        let slide = ComposerSlide { child: editor_lane.into_any_element(), progress: self.progress, pane_glass, completing, bounds: anchor, corner };
        // A real fixed-width slot matches the navigation hit lane. Only the
        // Composer's row gives way horizontally; history keeps its own viewport.
        let composer = div().w_full().max_h_full().flex_none().flex().items_start()
            .when(reserve_navigation, |row| row.child(crate::chat_view::history_rail::navigation_slot()))
            .child(div().flex_1().min_w_0().max_h_full().flex().items_start().justify_center().child(slide));
        let mut request_lift = 0.;
        let requests = interactions.map(|(panel, id)| {
            let popup = clearance.is_some();
            let mut scroll = div().id(id.clone()).w_full().min_w_0().overflow_x_hidden().overflow_y_scroll().occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation());
            if popup && !cx.reduce_motion() {
                (scroll, request_lift) = crate::p4_models::panel_style::feedback(scroll, id,
                    panel.read(cx).input_generation(), true, crate::theme::NativePalette::default(), window, cx);
                scroll = scroll.on_mouse_move(|_, window, _| window.refresh());
            }
            // Apply the height budget to the scroller itself. A percentage inside
            // an auto-height plate would let the hit area grow past the glass.
            let scroll = scroll.child(panel);
            if popup {
                scroll.max_h_full().into_any_element()
            } else {
                div().relative().w_full().max_w(px(oneiron::REQUEST_WIDTH)).min_w_0().flex_none()
                    .when(!self.forced_colors, |d| d.child(crate::controls::content_glass::surface(
                        crate::controls::content_glass::SurfaceLevel::Raised, 18.)))
                    .child(scroll.max_h(px((content_height * 0.5).min(460.)))).into_any_element()
            }
        });
        if let Some(clearance) = clearance {
            column = column.child(oneiron::FloatingConversation {
                transcript: div().size_full().flex().flex_col().children(transcript).into_any_element(),
                navigation: navigation.map(|rail| div().relative().size_full().child(rail).into_any_element()),
                requests, request_glass: self.requests.clone(), request_lift, reserve_navigation,
                composer: composer.into_any_element(),
                bounds: self.bounds.clone(),
                topbar_inset,
                clearance,
            });
        } else {
            column = column.children(transcript).children(navigation).children(requests).child(composer);
        }
        frame.finish(content.pb(px(bottom)).child(column), self.chat_frame.clone())
    }
}

/// Offset the real subtree after flex layout. All child prepaint measurements
/// (and the paint that consumes them) therefore see the same translated bounds.
struct ComposerSlide {
    child: AnyElement,
    progress: f32,
    pane_glass: Option<(ComposerBounds, AttachmentControl)>,
    completing: bool,
    bounds: ComposerBounds,
    corner: Option<(Rc<RefCell<oneiron::CornerFocus>>, gpui::EntityId)>,
}

impl IntoElement for ComposerSlide {
    type Element = Self;
    fn into_element(self) -> Self { self }
}

impl Element for ComposerSlide {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> Self::PrepaintState {
        let mask = window.content_mask().bounds;
        let bottom = if self.pane_glass.is_some() { mask.bottom() } else { window.viewport_size().height };
        let distance = (bottom - bounds.origin.y).max(px(0.));
        window.with_element_offset(point(px(0.), distance * self.progress), |window| {
            self.child.prepaint(window, cx);
        });
        // A split pane or slide can expose only part of 3000. Publish the
        // original contour with its actual scissor until the visible area is empty.
        let viewport = Bounds::new(point(px(0.), px(0.)), window.viewport_size());
        {
            let mut shell = self.bounds.borrow_mut();
            *shell = (*shell).and_then(|face| face.clipped(mask, viewport));
        }
        if let Some((shell, attachment)) = &self.pane_glass {
            // 3001 still has no separate optical scissor. Retire just that
            // attachment when its full glass extends outside the pane.
            let visible = mask.intersect(&viewport);
            let inside = |bounds: Bounds<Pixels>| bounds.left() >= visible.left() && bounds.right() <= visible.right()
                && bounds.top() >= visible.top() && bounds.bottom() <= visible.bottom();
            let mut attachment = attachment.borrow_mut();
            if shell.borrow().is_none() || attachment.geometry.is_some_and(|g| !inside(g.glass)) {
                attachment.geometry = None;
            }
        }
        if let Some((corner, owner)) = &self.corner {
            let mut corner = corner.borrow_mut();
            let mut shell = self.bounds.borrow_mut();
            let visible = shell.as_mut().filter(|s| s.clip.size.width > px(0.) && s.clip.size.height > px(0.));
            let hidden = visible.is_none();
            if std::mem::replace(&mut corner.layout_hidden, hidden) && !hidden {
                // Geometry recovered after the host sampled; wake it once.
                let owner = *owner;
                window.defer(cx, move |window, cx| { cx.notify(owner); window.refresh(); });
            }
            if let Some(face) = visible { face.corner_gain = corner.displayed; }
            else { corner.retire(); }
        }
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        if self.completing {
            // Ancestor of the Textarea: reserve completion keys while the
            // common disclosure opens, without changing its focus owner.
            window.set_key_context(gpui::KeyContext::parse(slash_panel::KEY_CONTEXT).expect("valid slash context"));
        }
        self.child.paint(window, cx);
    }
}
