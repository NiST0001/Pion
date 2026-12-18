//! Compose the tab strip and publish its measured geometry.

use pion_native_dev::scroll::SmoothViewport;
use super::*;

impl TopbarView {
    pub(super) fn tab_title(&self, id: TabId, slot: usize, window: &Window) -> gpui::Div {
        let label = div().child(id.title());
        let press = self.gesture.as_ref().filter(|(g, _)| g.tab == id && !g.dragging() && self.valid_gesture(window));
        if self.reduced_motion || self.forced {
            return label.when(self.hold_ready && press.is_some(), |d| d.font_weight(gpui::FontWeight::BOLD));
        }
        let now = self.started.elapsed();
        let progress = press.and_then(|(g, layout)| model::title_progress(Some(g), now).map(|(_, value)| (value, *layout)))
            .or_else(|| {
                let fade = self.title_fade.filter(|fade| fade.tab == id && self.valid_title_fade(*fade, window))?;
                Some((fade.strength(now)?, fade.layout))
            });
        label.when_some(progress, |d, (strength, layout)| {
            let state = self.shared.clone();
            let measured = self.measured.clone();
            d.relative().child(canvas(move |bounds, window, _| {
                HeldTitle::measured(bounds, window.content_mask().bounds, layout.slots[slot], strength)
            }, move |_, title, _, _| {
                // Reject reflow after all primary and child slots have prepainted.
                if *measured.borrow() == Some(layout) { state.borrow_mut().held_title = title; }
            }).absolute().inset_0().size_full())
        })
    }
}

impl Render for TopbarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.shared.clone();
        let viewport_size = window.viewport_size();
        let scale = window.scale_factor();
        let viewport = [f32::from(viewport_size.width), f32::from(viewport_size.height)];
        let visible = self.surface_state(window).0;
        let forced = self.forced;
        let oneiron = self.oneiron.enabled;
        let media_lamp = self.ui_lights && !forced && !oneiron;
        let media_text_selection = !self.ui_lights && !forced && !oneiron;
        let measured = self.measured.clone();
        let indicator_owner = cx.entity();
        let on_move = cx.listener(|this, event: &MouseMoveEvent, window, cx| {
            if this.gesture.is_none() {
                // A slop tail can outlive the press while Wayland still delivers grab motion.
                if this.title_fade.is_some_and(|fade| !fade.layout.in_window(event.position)) {
                    this.rollback(window, cx);
                }
                return;
            }
            let blocked = this.navigation_blocked(window, cx, false);
            this.set_input_guard(blocked, window, cx);
            if !blocked { this.pointer_move(event, window, cx); }
        });
        let on_up = cx.listener(|this, event: &MouseUpEvent, window, cx| {
            if this.gesture.is_none() {
                if event.button == MouseButton::Left
                    && this.title_fade.is_some_and(|fade| !fade.layout.in_window(event.position)) {
                    this.rollback(window, cx);
                }
                return;
            }
            if event.button != MouseButton::Left {
                this.rollback(window, cx);
                return;
            }
            let blocked = this.navigation_blocked(window, cx, false);
            this.set_input_guard(blocked, window, cx);
            if !blocked { this.pointer_up(event, window, cx); }
        });
        let on_exit = cx.listener(|this, _: &MouseExitEvent, window, cx| this.rollback(window, cx));
        let on_scroll = cx.listener(|this, _: &ScrollEvent, window, cx| this.rollback(window, cx));
        let geometry = canvas(move |bounds, window, cx| {
            *measured.borrow_mut() = None;
            let x = f32::from(bounds.origin.x); let y = f32::from(bounds.origin.y);
            let w = f32::from(bounds.size.width); let h = f32::from(bounds.size.height);
            let mut state = state.borrow_mut();
            state.lights.clear();
            state.held_title = None;
            let glass = if visible { glass_layout([x, y], [w, h], viewport) } else { None };
            // Layout reprojection is immediate. Keep the 240 ms slide for tab
            // changes, while a configure adopts the new measured destination.
            if indicator_layout_changed(state.glass, glass) {
                indicator_owner.update(cx, |this, _| this.oneiron.retire_indicator());
            }
            state.glass = glass;
            state.glass_clip = state.glass.and_then(|_| {
                let clip = bounds.intersect(&window.content_mask().bounds);
                (!clip.is_empty()).then_some(clip)
            });
        }, move |_, _, window, _| {
            // Capture across the window; the final release is evaluated at its own position.
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture { on_move(event, window, cx); }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture { on_up(event, window, cx); }
            });
            window.on_mouse_event(move |event: &MouseExitEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture { on_exit(event, window, cx); }
            });
            window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture { on_scroll(event, window, cx); }
            });
        }).absolute().inset_0().size_full();

        let fg = rgb(if forced { 0xffffff } else if oneiron { 0xe4e0d9 } else { 0xe8f4f5 });
        let now = self.started.elapsed().as_secs_f64();
        let compact = viewport_size.width < px(1000.);
        let narrow = viewport_size.width < px(700.);
        let left_reserve = px(if narrow { 112. } else if compact { 128. } else { 180. });
        let right_reserve = px(if narrow { 86. } else if compact { 128. } else { 180. });
        let mut content = div().absolute().left(px(10.)).right(px(10.)).top(px(0.)).bottom(px(0.))
            .flex().items_center()
            .when(oneiron, |d| d.left(left_reserve).right(right_reserve).justify_center())
            .on_key_down(cx.listener(Self::strip_navigation));
        let mut memory_branch = None;
        let settings = self.settings;
        if visible {
            content = content.capture_any_mouse_down(cx.listener(Self::pointer_down));
        }
        // Settings projects into the body; the strip keeps the same layout and focus identities.
        let tabs = {
            let profile = self.dock.profile();
            let enabled = self.accepts_input(window);
            let hover_feedback = (profile || oneiron || media_text_selection) && enabled;
            let animate_hover = hover_feedback && !forced && !self.reduced_motion;
            self.tab_hover_displayed = self.tab_hover.each_mut().map(|fade| {
                if animate_hover {
                    if fade.active(now) { window.request_animation_frame(); }
                    fade.sample(now)
                } else { 0. }
            });
            let profile_order;
            let diagnostic_order;
            let order: &[TabId] = if profile {
                profile_order = self.display_order(self.profile_order);
                &profile_order
            } else {
                diagnostic_order = self.display_order(self.order);
                &diagnostic_order
            };
            let memory_open = self.oneiron.memory_open;
            let immediate = forced || self.reduced_motion || !visible;
            let memory = if !oneiron { 1. } else {
                oneiron::branch_amount(&mut self.oneiron.memory_slide, memory_open, now, immediate, window)
            };
            self.oneiron.memory_shown = memory;
            if oneiron && !memory_open {
                for id in [TabId::Memory, TabId::BotStatus] {
                    let i = index(PROFILE_TABS, id);
                    self.tab_hover[i] = ScalarTransition::default();
                    self.tab_hover_displayed[i] = 0.;
                }
            }
            let pitch = if compact { 82. } else { 100. };
            let slots = Rc::new(RefCell::new(Slots::default()));
            let (creation_width, mut creation_links) = self.creation_links(&slots, pitch, immediate, now, window, cx);
            let strip_width = order.iter().map(|id| if id.bot_child() {
                oneiron::child_width(id.title(), compact, memory)
            } else { pitch }).sum::<f32>() + creation_width;
            let mut tabs = div().id("workspace-tabs").flex().flex_1().min_w_0().h_full()
                .when(oneiron, |row| row.max_w(px(strip_width)))
                .when(profile || oneiron, |row| row.role(Role::TabList).aria_label("工作区页签"));
            let gesture = self.gesture.as_ref().filter(|_| self.valid_gesture(window)).map(|(g, _)| g);
            let dragging = gesture.filter(|g| g.dragging()).map(|g| g.tab);
            let destination = gesture.and_then(|g| g.drag_preview()).and_then(|(_, target)| match target {
                Target::Slot(slot) => Some(slot),
                _ => None,
            });
            let static_feedback = self.reduced_motion || forced;
            let guide_ink = self.drag_ink();
            let title_ink = if forced { fg } else if oneiron { rgb(0xaaa59e) } else { rgb(0xb1c3c8) };
            let selected_index = self.selected_slot();
            let position = if dragging.is_some() || self.layout_changed { selected_index as f32 } else { self.position };
            let count = order.len();
            let mut visual: Vec<_> = order.iter().copied().enumerate().collect();
            if oneiron {
                visual.retain(|&(_, id)| !id.bot_child() || memory > 0.);
                visual.sort_by_key(|&(_, id)| match id { TabId::Memory => 0, TabId::BotStatus => 1, _ => 2 });
            }
            let last = visual.last().map(|&(i, _)| i);
            for (i, id) in visual {
                let child = oneiron && id.bot_child();
                if !child && !creation_links.is_empty() {
                    tabs = tabs.children(creation_links.drain(..));
                }
                let enabled = enabled && (!child || memory_open);
                let hover_feedback = hover_feedback && enabled;
                let state = self.shared.clone();
                let measured = self.measured.clone();
                let slots = slots.clone();
                let current = id == self.selected;
                let selected = self.selected_navigation() == OneironNav::Tab(id);
                let identity = index(PROFILE_TABS, id);
                let inset = if child { oneiron::MEMORY_INSET } else { 16. };
                let (selection, selected_bar) = oneiron.then(|| self.oneiron_indicator(4 + identity, selected, inset, now, window))
                    .map_or((0., None), |(selection, bar)| (selection, Some(bar)));
                let label = id.title();
                let title = self.tab_title(id, i, window);
                let lamp_slot = canvas(move |bounds, window, _| {
                    let mut slots = slots.borrow_mut();
                    slots[i] = if child && !memory_open { Bounds::default() } else { bounds };
                    let mut state = state.borrow_mut();
                    let glass = state.glass?;
                    let slot = |bounds: Bounds<Pixels>| Slot::measure(bounds.origin.x.into(),
                        bounds.origin.y.into(), bounds.size.width.into());
                    // Both hit testing and the lamp consume this frame's actual layout.
                    let mask = window.content_mask().bounds;
                    let clip_x = (profile || oneiron).then(|| [mask.left().into(), mask.right().into()]);
                    if last == Some(i) {
                        let bar = Bounds { origin: point(px(glass.x), px(glass.y)), size: gpui::size(px(glass.width), px(glass.height)) };
                        *measured.borrow_mut() = Some(Layout {
                            slots: *slots, clip: (profile || oneiron).then_some(mask), bar, viewport: viewport_size, scale,
                        });
                        if !settings && media_lamp {
                            state.lights.extend(project(&slots.map(slot)[..count], position).lamp(glass, clip_x));
                        }
                    }
                    if forced && selected && !oneiron { slot(bounds).lamp(glass, clip_x) } else { None }
                }, |_, light, window, _| {
                    if let Some(path) = light.and_then(high_contrast_tab) { window.paint_path(path, rgb(0xffffff)); }
                }).absolute().inset_0().size_full();
                let mut highlight = fg;
                highlight.a = self.tab_hover_displayed[identity];
                let base_ink = if hover_feedback { title_ink.blend(highlight) } else { title_ink };
                // Leave room for the existing hover gradient on the selected media tab.
                let text_ink = if media_text_selection && selected {
                    oneiron::selected_title_ink(base_ink, 0.8)
                } else if oneiron && !forced {
                    oneiron::selected_title_ink(base_ink, selection)
                } else { base_ink };
                let title = if child && id == TabId::BotStatus {
                    oneiron::child_title(title, if compact { 22. } else { 24. })
                } else if child {
                    let (title, branch) = oneiron::memory_title(title, if compact { 22. } else { 24. }, text_ink.opacity(memory));
                    memory_branch = Some(branch);
                    title
                } else { title };
                tabs = tabs.child(Button::new((gpui::ElementId::from("topbar-tab"), id.key())).relative().flex_1()
                    .min_w(px(if oneiron && compact { 68. } else if profile || oneiron { 76. } else { 0. }))
                    .max_w(px(if oneiron { 104. } else { 88. })).h_full()
                    .track_focus(&self.focus[identity])
                    .flex().items_center().justify_center().whitespace_nowrap()
                    .border_0().text_size(px(if !oneiron { 22. } else if compact { 20. } else { 24. }))
                    .when(oneiron, |b| b.bg(gpui::transparent_black()).px(px(6.)))
                    .when(child, |b| oneiron::child_button(b, label, compact, memory))
                    .text_color(text_ink)
                    .disabled(!enabled)
                    // Keep the workspace group reachable from Home/Bot even
                    // when the active-route underline belongs to a nav button.
                    .when(profile, |b| b.role(Role::Tab).aria_selected(selected).tab_stop(enabled && current).px(px(0.)))
                    .when(hover_feedback, |b| b.cursor_pointer()
                        .when(static_feedback, |b| b.hover(|s| s.font_weight(gpui::FontWeight::SEMIBOLD)))
                        .when(!static_feedback, |b| b.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            let now = this.started.elapsed().as_secs_f64();
                            this.tab_hover[identity] = ScalarTransition::new(this.tab_hover_displayed[identity]);
                            this.tab_hover[identity].retarget(now, if *hovered { 1. } else { 0. }, if *hovered { 0.160 } else { 0.220 });
                            cx.notify();
                        }))))
                    .children(selected_bar)
                    .when(dragging == Some(id), |b| b.cursor_grabbing())
                    // Selection uses color; font weight distinguishes keyboard focus.
                    .focus_visible(|s| s.font_weight(gpui::FontWeight::SEMIBOLD))
                    .accessibility_label(if child { if id == TabId::Memory { "智能体，记忆" } else { "智能体，状态" } } else { label })
                    .when(visible, |b| b.child(lamp_slot))
                    .when(destination == Some(i), |b| b.child(div().absolute().top(px(13.)).left(px(4.)).right(px(4.))
                        .h(px(4.)).bg(guide_ink)))
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        if !crate::controls::primary_activation(event) || matches!(event, ClickEvent::Mouse(_)) {
                            return; // Pointer activation belongs to the shared press/release gesture.
                        }
                        cx.stop_propagation();
                        let blocked = this.navigation_blocked(window, cx, true);
                        this.set_input_guard(blocked, window, cx);
                        if this.accepts_input(window) { this.request_navigation(OneironNav::Tab(id), window, cx); }
                    }))
                    .child(title));
            }
            tabs.when(profile || oneiron, |tabs| tabs.smooth_x(window, cx, Some(&self.tab_scroll)))
        };
        if oneiron { content = content.child(self.oneiron_links(false, memory_branch, now, window, cx)); }
        content = content.child(tabs).child(self.oneiron_links(true, None, now, window, cx));
        // Oneiron chrome stays outside the centered navigation and measured tab slots.
        let chrome = self.window_buttons(window, cx);
        let chrome = if oneiron {
            Some(div().absolute().right(px(14.)).top(px(0.)).h_full().flex().items_center().children(chrome))
        } else {
            content = content.children(chrome);
            None
        };
        let wordmark = oneiron.then(|| self.oneiron_wordmark(window));
        // Measure the outer layout before the content (and any contrast outline) prepaints.
        div().id("topbar-chrome").relative().w_full().h(px(TOPBAR_HEIGHT)).flex_shrink_0()
            // The chrome, including empty space, is the hit target above the
            // scroller. Offer wheel events to the tab scroller first, then
            // consume the rest before the overlaid body can see them.
            .when(oneiron, |d| d.occlude().on_scroll(|_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            }))
            .child(geometry)
            .child(div().relative().w_full().h_full()
                .when(forced, |d| d.border_1().border_color(rgb(0xffffff)))
                .child(content)
                .children(wordmark)
                .children(chrome))
    }
}
