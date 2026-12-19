//! Route the retained chat pane, its editor and settings through the host page lifecycle.

use super::*;
use crate::chat_view::local_draft_id;

impl MainView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, bounds: ComposerBounds, attachment: AttachmentControl, picker: Picker, forced_colors: bool, chat_frame: ChatFrameState) -> Self {
        let composer = cx.new(|cx| ComposerView::new(window, cx, attachment, picker, forced_colors));
        composer.update(cx, |view, cx| {
            view.sender_published = Some(chat_frame.clone());
            view.editor.input.update(cx, |input, cx| input.focus(window, cx));
        });
        // The compositor can skip presenting while hidden or inactive. Retire
        // the lights on the event even if no frame sees the paused state.
        cx.observe_window_activation(window, |this: &mut Self, window, cx| {
            if !window.is_window_active() {
                this.composer.update(cx, |view, _| view.retire_sender_hover());
                this.retire_corner_focus();
                this.retire_status();
                this.dismiss_slash(window, cx);
            }
            cx.notify();
        }).detach();
        cx.observe_window_visibility(window, |this: &mut Self, _, window, cx| {
            if !window.is_visible() {
                this.composer.update(cx, |view, _| view.retire_sender_hover());
                this.retire_corner_focus();
                this.chat.retire_history_placement();
                this.retire_status();
                this.dismiss_slash(window, cx);
            }
            cx.notify();
        }).detach();
        cx.observe_window_bounds(window, |this: &mut Self, window, cx| {
            this.chat.retire_history_placement();
            this.retire_status();
            this.dismiss_slash(window, cx);
            cx.notify();
        }).detach();
        cx.on_release(|this: &mut Self, _| {
            this.retire_corner_focus();
            this.retire_status();
        }).detach();
        let slash_observer = cx.observe(&composer, |_, _, cx| cx.notify());
        let picker_activity = cx.subscribe(&composer, |this, _, event: &SessionPickerEvent, cx| {
            if this.chat.observe_session_picker(&event.route, event.status) {
                this.status_press = None;
                this.chat_scope = this.chat_scope.wrapping_add(1);
                this.chat_frame.borrow_mut().status_lights.clear();
                cx.notify();
            }
        });
        let backend_composer_event = cx.subscribe(&composer, |_, _, event: &BackendComposerEvent, cx| cx.emit(event.clone()));
        let backend_picker_completion = cx.subscribe_in(&composer, window, |_, composer, event: &BackendFileSelection, window, cx| {
            let view = composer.read(cx);
            let picked = &event.picked;
            let current_request = {
                let picker = view.picker.borrow();
                !picker.closing() && match event.picker_id {
                    Some(id) => picker.phase(id) == Some(PickerPhase::Selected),
                    None => window.is_window_active() && !picker.is_busy(),
                }
            };
            if current_request && !view.blocked && !view.editor_frozen() && window.is_visible()
                && view.backend_media_epoch == event.epoch
                && view.backend_media_scope() == Some((picked.route.as_str(), picked.selection))
                && gpui_base::active_focus_trap(window, cx).is_none()
            {
                let current = composer.update(cx, |view, cx| {
                    !view.editor.has_preedit(window, cx) && view.editor.receipt(cx) == picked.draft
                });
                if current { cx.emit(picked.clone()); }
            }
        });
        let wallpaper_editor = cx.new(|cx| crate::dot_background::ui::WallpaperEditor::new(window, forced_colors, cx));
        cx.subscribe(&wallpaper_editor, |_, _, settings: &crate::dot_background::WallpaperSettings, cx| cx.emit(settings.clone())).detach();
        Self {
            composer, bounds, media_click: None, thumbnails: Default::default(), editor_height: Rc::new(Cell::new(px(COMPOSER_MIN_HEIGHT))),
            picker_row_height: Rc::new(Cell::new(None)),
            _picker_activity: picker_activity, _backend_composer_event: backend_composer_event,
            _backend_picker_completion: backend_picker_completion,
            _slash_observer: slash_observer, slide: ScalarTransition::default(), hosted_page_motion: false, clock: MotionClock::default(),
            started: Instant::now(), progress: 0.0, section: None, settings_body: None, settings_preview: None,
            appearance: pion_native_dev::p4_preferences::AppearanceExtras { wallpaper: wallpaper_editor.clone().into(), opening: None, graphics: None, scroll: gpui::ScrollHandle::new() },
            wallpaper_editor, forced_colors,
            settings: false, panel_open: false, restore_focus: false,
            chat: ChatView::default(), child: None, backend_panel: None, requests: Default::default(), chat_frame, chat_scratch: ChatFrameState::default(),
            chat_tab: CHAT_TAB, chat_scope: 0, status_press: None, had_drawer_room: false, had_picker_room: false, had_header: false,
            command_input: false, picker_frame: (0., false), picker_completion: None,
            editor_rows: 20, row_limit: 20, sizing: Default::default(), run_meter: Default::default(), pane_height: None, topbar_inset: px(0.),
            #[cfg(test)]
            headless_picker_input: None,
            oneiron: false, oneiron_home: false,
            corner_focus: Default::default(), corner_host_blocked: false,
        }
    }

    #[cfg(test)]
    pub(crate) fn present_history_layout_for_test(&mut self) {
        self.headless_picker_input = Some(true);
        self.chat.present_history_layout_for_test();
    }

    pub(crate) fn history_preview_glass(&self) -> crate::chat_view::OverlayGlass { self.chat.history_preview_glass() }

    pub(crate) fn history_preview_allowed(&self) -> Rc<Cell<bool>> { self.chat.history_preview_allowed() }

    /// Gate the optical cue for workspace overlays or an unmounted Chat pane.
    /// The host supplies presentation ownership; editor IME is independent.
    pub(crate) fn set_composer_corner_blocked(&mut self, blocked: bool, cx: &mut Context<Self>) {
        if self.corner_host_blocked == blocked { return; }
        self.corner_host_blocked = blocked;
        if blocked {
            self.composer.update(cx, |view, _| {
                view.sender_scratch = None;
                view.retire_sender_hover();
            });
            self.retire_corner_focus();
        }
        cx.notify();
    }

    pub(crate) fn set_ui_lights_enabled(&mut self, enabled: bool) {
        if enabled == self.chat.ui_lights_enabled() { return; }
        self.chat.set_ui_lights_enabled(enabled);
        if !enabled { self.retire_corner_focus(); }
    }

    pub(super) fn retire_corner_focus(&self) {
        self.corner_focus.borrow_mut().retire();
        if let Some(measured) = self.bounds.borrow_mut().as_mut() { measured.corner_gain = 0.; }
    }

    /// Change presentation only; the editor, chat state and selected backend remain owned in place.
    pub fn set_oneiron(&mut self, enabled: bool, home: bool, window: &mut Window, cx: &mut Context<Self>) {
        let home = enabled && home;
        if (self.oneiron, self.oneiron_home) == (enabled, home) { return; }
        self.oneiron = enabled;
        self.oneiron_home = home;
        self.chat.set_quiet_status(enabled);
        self.retire_corner_focus();
        *self.bounds.borrow_mut() = None;
        self.chat.retire_history_placement();
        self.retire_status();
        self.composer.update(cx, |view, cx| {
            view.oneiron = enabled;
            view.oneiron_home = home;
            view.retire_sender();
            view.attachment.borrow_mut().geometry = None;
            let style = oneiron::editor_style(enabled, view.forced_colors);
            view.editor.input.update(cx, |input, cx| {
                input.set_editor_style(style);
                input.set_placeholder(if home { "今天想一起做些什么？" } else { "写点什么" }, window, cx);
            });
            cx.notify();
        });
        self.update_composer(window, cx);
        cx.notify();
    }

    /// Only local diagnostic settings create this panel; its transport stays inactive at epoch zero.
    fn prepare_settings_preview(&mut self, section: &str, inset: Pixels, window: &mut Window, cx: &mut Context<Self>) {
        use pion_native_dev::p4_preferences::{PreferencesPage, PreferencesPanel};
        let page = match section {
            "通用" => PreferencesPage::General,
            "外观" => PreferencesPage::Appearance,
            "关于" => PreferencesPage::About,
            _ => return,
        };
        let created = self.settings_preview.is_none();
        if created {
            let editors = self.appearance.clone();
            let palette = if self.forced_colors { crate::theme::NativePalette::Contrast } else { crate::theme::NativePalette::DivisionDark };
            self.settings_preview = Some(cx.new(|cx| {
                let mut panel = PreferencesPanel::new(Rc::new(Cell::new(0)), palette, window, cx);
                panel.set_appearance_extra(editors, cx);
                // Compile-time repository metadata, with no profile, SDK or authentication reads.
                let package: serde_json::Value = serde_json::from_str(include_str!("../../../../package.json"))
                    .expect("compile-time package metadata");
                if let (Some(version), Some(license)) = (package["version"].as_str(), package["license"].as_str()) {
                    panel.set_preview_about(version, license, cx);
                }
                panel
            }));
        }
        if let Some(preview) = &self.settings_preview {
            preview.update(cx, |panel, cx| {
                panel.set_topbar_inset(inset, cx);
                if created || panel.page() != page { panel.set_page(page, cx); }
            });
        }
    }

    /// Adopt confirmed wallpaper settings; drafting alone has no renderer or I/O side effects.
    pub(crate) fn set_wallpaper(&mut self, settings: &crate::dot_background::WallpaperSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.wallpaper_editor.update(cx, |editor, cx| editor.set_settings(settings, window, cx));
    }

    pub(crate) fn set_wallpaper_palette(&self, palette: crate::theme::NativePalette, cx: &mut gpui::App) {
        self.wallpaper_editor.update(cx, |editor, cx| editor.set_palette(palette, cx));
    }

    pub(crate) fn set_wallpaper_status(&mut self, status: Option<String>, cx: &mut Context<Self>) {
        self.wallpaper_editor.update(cx, |editor, cx| editor.set_status(status, cx));
    }

    pub(crate) fn set_backend_panel(&mut self, panel: Entity<crate::backend_interactions::InteractionPanel>, cx: &mut Context<Self>) {
        cx.observe(&panel, |_, _, cx| cx.notify()).detach();
        self.chat.set_queue_slot(panel.clone());
        self.backend_panel = Some(panel);
    }

    pub(crate) fn set_topbar_inset(&mut self, inset: Pixels, cx: &mut Context<Self>) {
        if self.topbar_inset == inset { return; }
        self.topbar_inset = inset;
        self.status_press = None;
        cx.notify();
    }

    /// The host supplies the logical content height after both header reserves.
    /// `None` keeps the original full-window layout budget.
    pub fn set_pane_height(&mut self, height: Option<f32>, cx: &mut Context<Self>) {
        let height = height.map(|height| if height.is_finite() { height.max(0.) } else { 0. });
        if self.pane_height == height { return; }
        self.pane_height = height;
        self.chat_scope = self.chat_scope.wrapping_add(1);
        self.status_press = None;
        self.chat_frame.borrow_mut().clear();
        let hidden = self.pane_too_short();
        if hidden {
            self.retire_corner_focus();
            *self.bounds.borrow_mut() = None;
        }
        self.composer.update(cx, |view, cx| {
            if hidden {
                view.attachment.borrow_mut().geometry = None;
                view.slash.dismiss();
            }
            view.attachment_press = None;
            view.retire_sender();
            view.editor.scroll.cancel();
            cx.notify();
        });
        cx.notify();
    }

    pub(super) fn content_height(&self, window: &Window) -> f32 {
        self.pane_height.unwrap_or_else(|| window.viewport_size().height.as_f32() - TOPBAR_RESERVE)
    }

    pub(super) fn pane_too_short(&self) -> bool {
        self.pane_height.is_some_and(|height| height < COMPOSER_MIN_HEIGHT + 1.)
    }

    /// Returns true when the Chat pane remounts and needs its current command and media bindings.
    pub fn set_chat_context(&mut self, bot_mode: bool, route: &str, tab: &'static str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let changed_tab = self.chat_tab != tab;
        if !self.chat.on_route(bot_mode, route) || changed_tab {
            self.retire_corner_focus();
            self.dismiss_slash(window, cx);
            self.chat.retire_drawer_focus(true, window, cx);
            if !self.chat.set_route(bot_mode, route) && self.chat_tab == CHAT_TAB {
                self.chat.retire_history_placement();
            }
            self.picker_completion = None;
            if !bot_mode && self.composer.read(cx).backend.is_some() { self.chat.use_backend(); }
            let rows = self.editor_rows;
            let transfer_focus = self.composer.update(cx, |v, cx| {
                v.attachment_press = None;
                v.set_backend_media_selection(None);
                v.backend_command_admitted = false;
                v.slash.set_levels(&[]);
                v.retire_sender();
                v.route = (tab == CHAT_TAB).then(|| (bot_mode, route.to_owned()));
                let selected = (!bot_mode && !route.is_empty()).then(|| route.to_owned());
                if v.backend.is_some() && v.selected_backend_route != selected {
                    v.backend = Some(BackendComposerAdmission::Unavailable);
                }
                v.selected_backend_route = selected;
                let key = if bot_mode { EditorKey::Bot(route.to_owned()) }
                    else if v.backend.is_some() { EditorKey::Backend(v.selected_backend_route.clone()) }
                    else { EditorKey::Preview(local_draft_id(false, route)) };
                v.select_editor(key, rows, window, cx)
            });
            self.status_press = None;
            self.chat.suspend_status();
            self.chat_tab = tab;
            self.chat_scope = self.chat_scope.wrapping_add(1);
            self.chat_frame.borrow_mut().clear();
            if changed_tab {
                // The Settings slide belongs to Chat; switching tabs tears down
                // the old presentation immediately, without moving its state.
                self.progress = if self.settings { 1. } else { 0. };
                self.slide = ScalarTransition::new(self.progress);
                self.had_drawer_room = false;
                self.had_picker_room = false;
                self.had_header = false;
                self.restore_focus = tab == CHAT_TAB && !self.settings && !self.panel_open && window.focused(cx).is_none();
            } else if transfer_focus {
                self.restore_focus = true;
            }
            self.update_composer(window, cx);
            cx.notify();
        }
        changed_tab && tab == CHAT_TAB
    }

    pub(crate) fn project_child(&mut self, source: &crate::child_sessions::ChildSessions, window: &mut Window, cx: &mut Context<Self>) {
        let showing = self.child.is_some();
        if !crate::chat_view::ChildTranscript::sync(&mut self.child, source, cx) { return; }
        if showing != self.child.is_some() {
            self.chat_scope = self.chat_scope.wrapping_add(1);
            self.status_press = None;
            self.chat.retire_drawer_focus(true, window, cx);
            self.requests.face.set(None);
            self.chat_frame.borrow_mut().clear();
            if !showing {
                self.chat.retire_history_placement();
                self.chat.retire_history_images(window);
            }
            self.update_composer(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn viewing_child(&self) -> bool { self.child.is_some() }

    pub fn can_open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        !self.panel_open && !self.navigation_blocked(window, cx, true)
    }

    pub fn navigation_blocked(&mut self, window: &mut Window, cx: &mut Context<Self>, admit: bool) -> bool {
        if self.settings && !self.panel_open {
            let wallpaper_composing = self.section == Some("外观")
                && self.wallpaper_editor.update(cx, |editor, cx| editor.navigation_composing(window, cx));
            let body_composing = self.settings_body.as_ref().is_some_and(|body|
                body.update(cx, |view, cx| view.settings_composing(window, cx)));
            let preview_composing = self.settings_body.is_none() && self.settings_preview.as_ref().is_some_and(|body|
                body.update(cx, |view, cx| view.settings_composing(window, cx)));
            let composing = wallpaper_composing || body_composing || preview_composing;
            if composing { return true; }
        }
        self.composer.update(cx, |view, cx| {
            let picker = view.picker.borrow();
            if picker.is_busy() || picker.closing() { return true; }
            drop(picker);
            // Only the presented input's live marked text owns navigation.
            self.composer_input_presented(view) && view.search_composition_blocks(admit, window, cx)
                .unwrap_or_else(|| view.composition_blocks(admit, window, cx))
        })
    }

    /// Let a blank workspace take keyboard routing only after the editor's
    /// own modal/Settings focus restore has finished.
    pub(crate) fn workspace_focus_available(&self) -> bool {
        !self.settings && !self.panel_open && !self.composer_hidden() && !self.restore_focus
    }

    /// Return focus from the resume drawer to its original editor.
    pub(crate) fn focus_slash_mode_editor(&mut self, route: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.composer_hidden() { return false; }
        self.composer.update(cx, |view, cx| {
            if view.active_backend_route() != Some(route) || view.composition_blocks(false, window, cx) { return false; }
            view.editor.input.update(cx, |input, cx| input.focus(window, cx));
            true
        })
    }

    pub fn owns_text_focus(&self, window: &Window, cx: &App) -> bool {
        !self.composer_hidden() && self.composer.read(cx).visible_input().read(cx).focus_handle(cx).is_focused(window)
    }

    pub fn set_panel_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel_open == open { return; }
        self.panel_open = open;
        if open {
            self.dismiss_slash(window, cx);
            if self.model_picker_requested(cx) { self.pause_model_picker_input(cx); }
            else { self.chat.retire_drawer_focus(true, window, cx); }
        }
        self.retire_status();
        self.chat_scope = self.chat_scope.wrapping_add(1);
        // Root retires the actual panel focus; preserve focus owned by the workspace.
        self.update_composer(window, cx);
    }

    /// Root moves the retained whole page, including the optical editor shell.
    /// Retire the legacy editor-only Settings exit under that host.
    pub(crate) fn set_hosted_page_motion(&mut self) { self.hosted_page_motion = true; }

    /// Returns (composer fully hidden, page animation needs a frame, workspace effects need a frame).
    pub fn advance_page(&mut self, settings: bool, section: &'static str,
        settings_body: Option<Entity<crate::business_workbench::BusinessWorkbench>>, window: &mut Window, reduced: bool, panel_open: bool, cx: &mut Context<Self>) -> (bool, bool, bool) {
        // Apply the new destination before adjusting modal focus, so simultaneous
        // changes cannot transiently re-enable a departing composer.
        let changed_page = self.settings != settings;
        let chat_tab = self.chat_tab == CHAT_TAB;
        // The navigation owner retires departing Settings focus. Keep any
        // focus already transferred to the persistent topbar during the slide.
        self.settings = settings;
        let appearance = settings && section == "外观";
        let leading = if settings { self.topbar_inset } else { px(0.) };
        if settings && settings_body.is_none() {
            self.prepare_settings_preview(section, leading, window, cx);
        }
        self.wallpaper_editor.update(cx, |editor, cx| {
            editor.set_active(appearance && !panel_open);
            editor.set_embedded(appearance, cx);
            editor.set_topbar_inset(if appearance { leading } else { px(0.) }, cx);
        });
        if self.settings_body != settings_body {
            if let Some(body) = &self.settings_body { body.update(cx, |view, cx| view.set_topbar_inset(px(0.), cx)); }
        }
        if let Some(body) = &settings_body { body.update(cx, |view, cx| view.set_topbar_inset(leading, cx)); }
        if changed_page {
            self.dismiss_slash(window, cx);
            self.chat.retire_drawer_focus(true, window, cx);
            self.chat_scope = self.chat_scope.wrapping_add(1);
        }
        if settings { self.chat_frame.borrow_mut().clear(); }
        self.set_panel_open(panel_open, window, cx);
        let immediate = reduced || self.forced_colors;
        let running = chat_tab && !immediate && !panel_open && window.is_visible() && window.is_window_active();
        let target = if settings { 1.0 } else { 0.0 };
        let now = self.clock.advance(self.started.elapsed(), running);
        if immediate || !chat_tab || self.hosted_page_motion {
            self.slide = ScalarTransition::new(target);
        } else if changed_page {
            self.slide = ScalarTransition::new(self.progress);
            self.slide.retarget(now, target, 0.26);
        }
        let progress = self.slide.sample(now);
        let title = settings.then_some(section);
        if self.progress != progress || self.section != title || self.settings_body != settings_body {
            self.progress = progress;
            self.section = title;
            self.settings_body = settings_body;
            cx.notify();
        }
        self.update_composer(window, cx);
        let search_exit_ready = self.composer.update(cx, |view, cx| {
            view.editor_scroll_motion = running;
            view.update_scroll_gate(window, cx, view.editor.saw_preedit);
            view.model_search_exit_ready(window, cx)
        });
        // Base's unmark_text can be silent. Let the existing host frame wake
        // layout, where the drawer and route ownership are rechecked.
        if search_exit_ready { cx.notify(); }
        // Corner focus only animates a finite light. Keep the status controls
        // and picker on the same clock when that source is disabled.
        let corner_moving = self.chat.ui_lights_enabled() && self.advance_corner_focus(now, reduced, window, cx);
        let effects = self.status_effects(window, cx);
        if !effects { self.retire_status(); }
        let status_moving = if let Some(child) = self.child.as_mut() {
            let (changed, moving) = child.chat.advance_status(self.started.elapsed().as_secs_f64(),
                running && !settings, immediate, None);
            if changed { cx.notify(); }
            moving
        } else if self.status_header(window).is_some() {
            let picker = self.picker_status(cx);
            let seconds = self.started.elapsed().as_secs_f64();
            let (changed, moving) = self.chat.advance_status(seconds, running && effects, immediate, picker);
            let hover_admitted = effects && window.is_window_hovered() && !cx.has_active_drag()
                && !window.last_input_was_keyboard() && !window.last_input_was_touch()
                && gpui_base::active_focus_trap(window, cx).is_none();
            let (feedback_changed, feedback_moving) = if effects {
                self.chat.advance_session_feedback(seconds, hover_admitted, immediate)
            } else { (false, false) };
            let meter = running && effects && !self.oneiron_home && self.chat.run_activity(self.run_meter.style).is_some();
            if changed || feedback_changed || meter { cx.notify(); }
            moving || feedback_moving || meter
        } else {
            false
        };
        self.picker_frame = (now, immediate);
        let (page_changed, page_moving) = self.advance_status_pages(window, cx);
        if page_changed { cx.notify(); }
        (self.composer_hidden(), running && self.slide.active(now), status_moving || corner_moving || page_moving)
    }

    fn advance_corner_focus(&mut self, now: f64, reduced: bool, window: &Window, cx: &mut Context<Self>) -> bool {
        let view = self.composer.read(cx);
        let admitted = self.oneiron && !self.forced_colors && !self.corner_host_blocked
            && !view.blocked && (view.model_search.is_some() || !view.editor_frozen()) && window.is_visible() && window.is_window_active()
            && !self.picker_blocks_status(cx) && !cx.has_active_drag()
            && gpui_base::active_focus_trap(window, cx).is_none();
        let focus = admitted.then(|| view.visible_input().read(cx).focus_handle(cx).is_focused(window));
        let mut corner = self.corner_focus.borrow_mut();
        let previous = corner.displayed;
        let moving = corner.advance(now, focus, reduced);
        if corner.displayed != previous { cx.notify(); }
        moving
    }

    pub(super) fn update_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chat_tab = self.chat_tab == CHAT_TAB;
        // A height-only collapse drains the mounted search IME in sync_model_search.
        let leaving_chat = !chat_tab || self.settings || self.progress >= 1.;
        let blocked = leaving_chat || self.child.is_some() || self.panel_open || self.pane_too_short();
        if blocked { self.retire_corner_focus(); }
        let hidden = self.composer_hidden();
        if hidden { *self.bounds.borrow_mut() = None; }
        let can_restore_focus = self.status_window_visible(window) && self.status_window_active(window);
        let restore_focus = &mut self.restore_focus;
        self.composer.update(cx, |view, cx| {
            if leaving_chat && view.finish_model_search(false, window, cx) { *restore_focus = chat_tab; }
            if hidden {
                view.attachment.borrow_mut().geometry = None;
            }
            if view.blocked != blocked {
                view.blocked = blocked;
                view.retire_sender();
                if blocked {
                    view.slash.dismiss();
                    if view.editor_backend().is_some() {
                        view.retire_backend_media_gesture();
                        view.editor.clipboard_revision = view.editor.clipboard_revision.saturating_add(1);
                    } else {
                        view.attachment_press = None;
                        view.attachment.borrow_mut().hover(false);
                    }
                    view.editor.scroll.cancel();
                }
                let disabled = blocked || view.editor_frozen();
                view.editor.input.update(cx, |input, cx| {
                    let focus = input.focus_handle(cx).tab_stop(!blocked && view.model_search.is_none());
                    if blocked && focus.is_focused(window) {
                        // Only release focus still owned by this editor. A tab
                        // click may already have handed focus to the topbar.
                        *restore_focus = chat_tab;
                        window.blur(cx);
                    }
                    input.set_disabled(disabled, cx);
                });
                cx.notify();
            }
            if !blocked && *restore_focus && can_restore_focus {
                *restore_focus = false;
                let picker = view.picker.borrow();
                if view.model_search.is_none() && !picker.is_busy() && !picker.closing() && window.focused(cx).is_none()
                    && !window.has_active_prompt() && gpui_base::active_focus_trap(window, cx).is_none() {
                    drop(picker);
                    view.editor.input.update(cx, |input, cx| input.focus(window, cx));
                }
            }
        });
    }
}
