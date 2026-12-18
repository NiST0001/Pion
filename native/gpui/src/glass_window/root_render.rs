//! Root workspace projection, including prepaint and paint order and input capture.
use std::{cell::Cell, rc::Rc};
use gpui::{Context, DispatchPhase, KeyDownEvent, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent,
    Render, Window, canvas, div, prelude::*, px, rgb};
use pion_raytrace_lab::{glass_surface::GlassSurface, renderer::Renderer};
use crate::{business_workbench::Destination, controls::content_glass, dock_view, opening, topbar::{TabId, WindowControl}};
use super::{ChatPane, RootView, WORKSPACE_KEYS, frame_clock::schedule_tick,
    replay_layout::{ReplayBody, popup_replay_barrier}, shutdown};

fn media_sidebar(sidebar: impl IntoElement, glass: Rc<Cell<Option<GlassSurface>>>) -> gpui::Div {
    let measurement = canvas(move |bounds, window, _| {
        let viewport = window.viewport_size();
        glass.set((window.is_visible() && bounds.size.width > px(0.) && bounds.size.height > px(0.))
            .then(|| GlassSurface {
                x: bounds.origin.x.into(), y: bounds.origin.y.into(),
                width: bounds.size.width.into(), height: bounds.size.height.into(),
                viewport_width: viewport.width.into(), viewport_height: viewport.height.into(),
                corner_radius: 0.,
            }));
    }, |_, _, _, _| {}).absolute().inset_0().size_full();
    div().relative().flex().h_full().flex_shrink_0().child(measurement).child(sidebar)
}

impl RootView {
    /// The sidebar already admitted the hit. Recheck structural ownership at
    /// consumption, while transient window focus/visibility stays presentation-only.
    pub(crate) fn take_sidebar_chat_request(sidebar: &crate::sidebar::SidebarState, structural_blocked: bool,
        window: &Window, cx: &gpui::App) -> (Option<crate::sidebar::SidebarChatRequest>, bool) {
        let exposed = !structural_blocked && !cx.has_active_drag()
            && gpui_base::active_focus_trap(window, cx).is_none();
        (sidebar.borrow_mut().request_chat.take(), exposed)
    }

    fn opening_overlay(&mut self, home: bool) -> Option<impl IntoElement + use<>> {
        let (config, player) = self.opening.as_mut()?;
        let g = self.graphics.borrow();
        // The complete workspace still lays out and presents underneath. Don't
        // charge shader compilation or first-presentation time to the first clip.
        if home && g.error.is_none() {
            if !g.reported_frame { return Some(opening::overlay(None)); }
            if let Some(frame) = player.advance(g.started.elapsed(), *config, opening::Playback::Startup) {
                return Some(opening::overlay(Some(frame)));
            }
        }
        self.opening = None;
        None
    }
}

impl Render for RootView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        {
            let g = self.graphics.borrow();
            g.sidebar_glass.set(None);
            g.deferred_glass.clear();
            // A retiring window must not cause GPUI atlas allocation or new material work.
            if g.closing { return div().size_full().into_any_element(); }
            if !g.reported_frame {
                if let Some(error) = &g.error {
                    let detail: String = error.lines().next().unwrap_or_default().chars().take(160).collect();
                    let error_view = div().id("graphics-startup").size_full().px_6().py_6().text_color(rgb(0xffffff))
                        .child(format!("图形启动失败：{detail}（详情见启动日志）"));
                    return content_glass::collect(error_view, g.content_glass.clone(), false).into_any_element();
                }
                if g.renderer.is_none() {
                    // GPUI can fail before the first complete overlay reaches its present hook.
                    let owner = Rc::downgrade(&self.graphics);
                    window.on_next_frame(move |_, cx| {
                        let Some(owner) = owner.upgrade() else { return; };
                        let error = owner.borrow().registration_error.as_ref().and_then(|error| error.borrow().clone());
                        if let Some(error) = error {
                            owner.borrow_mut().fail(error);
                            shutdown::request(&owner, &cx.to_async());
                        }
                    });
                }
            }
        }
        self.graphics.borrow_mut().update_window(window);
        super::reflection_task::schedule(cx, &self.graphics);
        self.graphics.borrow().selected_session_glass.set(None);
        if self.divider_grab.is_some() && (!self.dock.resizing() || !self.divider_current(window)) {
            self.cancel_divider();
        }
        let (reduced, eligible, sidebar, ui_lights, lights_need_prepaint) = {
            let mut g = self.graphics.borrow_mut();
            // Consume each confirmed drop once.
            let order = g.topbar.borrow_mut().pending_committed_order.take();
            if let Some(order) = order {
                if let Err(error) = g.ui_store.save_topbar_order(order) {
                    eprintln!("[oneiron-native] topbar order save failed; keeping the new order in this window: {error}");
                }
            }
            if let Some(layout)=self.dock.take_commit() {
                if let Err(error)=g.ui_store.save_dock_layout(&layout) { eprintln!("[oneiron-native] dock layout save failed; retaining local layout: {error}"); }
            }
            (g.preferences.reduced_motion, g.active && !g.closing, g.sidebar.clone(),
                g.options.ui_lights, g.lights_need_prepaint)
        };
        let oneiron = self.graphics.borrow().oneiron;
        let creation_available = oneiron && self.creation_panel(cx).is_some_and(|panel| panel.read(cx).available());
        self.dock.set_creation_available(creation_available);
        if !creation_available && self.topbar.read(cx).selected_tab().creation().is_some() {
            self.topbar.update(cx, |bar, cx| bar.select(TabId::Chat, window, cx));
        }
        let media_open = self.media_dialog_open(cx);
        if !self.resume_drawer_allowed(window, cx) && let Some(backend) = &mut self.backend {
            backend.retire_resume_drawer();
        }
        self.sync_project_picker(window, cx);
        let project_picker_open = self.project_modal.is_some();
        let (request, section_request) = {
            let mut sidebar = sidebar.borrow_mut();
            sidebar.settings_business = self.backend.as_ref().and_then(|b| b.workbench()).is_some();
            (sidebar.settings_request.take(), sidebar.settings_section_request.take())
        };
        let settings_allowed = eligible && !self.modal_context() && !self.archive_composing(window, cx) && self.workbench_overlay_clear(window, cx);
        let mut entered = false;
        if let Some(settings) = request.filter(|&s| settings_allowed && s != self.settings_open) {
            // Admission precedes any blur/disable or sidebar flight. A rejected
            // click never becomes a deferred route change after the chooser/IME.
            if !settings || (!self.sidebar.update(cx, |view,cx| view.project_composing(window,cx,true))
                && self.content.update(cx, |view, cx| view.can_open_settings(window, cx))) {
                self.set_settings_page(settings, window, cx);
                entered = settings;
            }
        }
        let slash_auth = self.slash_auth_provider.take();
        let refresh_section = section_request.filter(|_| settings_allowed && self.settings_open
            && !self.content.update(cx, |view, cx| view.navigation_blocked(window, cx, true)));
        let refresh_current = refresh_section.is_some_and(|section| section == sidebar.borrow().section);
        if let Some(section) = refresh_section {
            sidebar.borrow_mut().section = section;
        }
        let full_page = self.full_page();
        let (dialog_blocked, project_glass) = {
            let g = self.graphics.borrow();
            let picker = g.picker.borrow();
            (full_page || self.modal_context() || media_open || project_picker_open || g.closing || picker.is_busy() || picker.closing(), g.project_glass.clone())
        };
        sidebar.borrow_mut().project_dialog_blocked = dialog_blocked;
        sidebar.borrow_mut().archive_open = self.context_page == Some(Destination::Archive);
        let marks_blocked = dialog_blocked || gpui_base::active_focus_trap(window, cx).is_some()
            || self.sidebar.read(cx).project_dialog_open();
        let dialog = self.sidebar.update(cx, |view, cx| {
            view.set_shell_style(oneiron, if oneiron { crate::topbar::TOPBAR_HEIGHT } else { 0. }, cx);
            view.set_ui_lights_enabled(ui_lights, cx);
            view.advance(window, reduced, false, marks_blocked, cx);
            project_glass.set(None);
            view.project_dialog(&project_glass, window, cx)
        });
        let file_picker = self.graphics.borrow().picker.clone();
        let file_open = file_picker.borrow().pending().is_some();
        let picker_overlay = if file_open {
            let project = self.backend.as_ref().map(|backend| backend.project_cwd());
            let palette = if self.graphics.borrow().preferences.forced_colors { crate::theme::NativePalette::Contrast } else { Default::default() };
            crate::system::file_picker::overlay(file_picker, project, self.glass_popup(900., 670., window), palette, window, cx)
        } else { self.project_picker_overlay(window, cx) };
        if dialog.is_some() || picker_overlay.is_some() || self.session_modal.is_some() { self.content.update(cx, |view, cx| view.dismiss_slash(window, cx)); }
        let blocked = media_open || project_picker_open || self.tab_input_blocked(window, cx, false);
        self.dock.enabled(!blocked && !full_page && self.context_page.is_none());
        let sidebar_structural_blocked = dialog_blocked || self.archive_composing(window, cx) || self.workbench_child_open(cx) || self.dock.resizing()
            || self.sidebar.read(cx).project_dialog_open()
            || self.sidebar.update(cx, |view, cx| view.project_composing(window, cx, false))
            || self.content.update(cx, |view, cx| view.navigation_blocked(window, cx, false));
        let (chat_request, sidebar_exposed) = Self::take_sidebar_chat_request(&sidebar, sidebar_structural_blocked, window, cx);
        let child_request = sidebar.borrow_mut().request_child.take().filter(|_| sidebar_exposed);
        let chat_requested = chat_request.is_some() || child_request.is_some();
        let pending_jump = sidebar.borrow_mut().pending_jump.take().filter(|jump|
            !blocked && !marks_blocked && self.backend.as_ref().is_some_and(|backend|
                !backend.catalog_navigation_pending() && backend.admits_pending_jump(jump, cx)));
        let footer_selecting = pending_jump.is_some();
        if (chat_requested && sidebar_exposed) || footer_selecting {
            self.leave_archive(window, cx);
            self.dock.set_home(false);
        }
        let window_chrome = (self.backend.is_some() && !self.modal_context())
            .then(|| self.window_control_allowed(window, cx));
        self.topbar.update(cx, |view, cx| {
            view.set_window_chrome(window_chrome, cx);
            view.set_ui_lights_enabled(ui_lights, cx);
            view.set_input_guard(blocked, window, cx);
            if (chat_requested && sidebar_exposed) || footer_selecting { view.select(TabId::Chat,window,cx); }
            view.advance(window, reduced, false, self.settings_open, cx);
        });
        let tab_keys = !self.sidebar.read(cx).row_menu_open()
            && self.owns_tab_keys(window, cx) && self.workspace_tab_scope(window, cx);
        let title = crate::sidebar::section_title(sidebar.borrow().section);
        let creation = self.topbar.read(cx).selected_tab().creation().filter(|_| !self.settings_open);
        let bot_target = self.sidebar.read(cx).bot_target();
        if !full_page && self.topbar.read(cx).selected_tab() != TabId::Chat {
            self.dock.set_home(false);
        }
        let home = self.dock.home() && !full_page && self.context_page.is_none();
        self.topbar.update(cx, |view, cx| {
            view.set_oneiron(oneiron, home, bot_target, cx);
            view.set_creation(creation_available, creation, cx);
        });
        self.content.update(cx, |view, cx| view.set_oneiron(oneiron, home, window, cx));
        let leave_child = home || bot_target || !full_page && self.topbar.read(cx).selected_tab() != TabId::Chat;
        if child_request.is_some() { self.cancel_keyword(cx); }
        let backend_visible = self.backend_visible(window, cx);
        let owner_visible = self.backend_owner_visible(window, cx);
        if let Some(backend) = &mut self.backend {
            if window.is_visible() { backend.set_active(owner_visible, cx); }
            if leave_child || footer_selecting { backend.children.select(None); }
            if let Some(jump) = pending_jump.filter(|jump| backend_visible && backend.admits_pending_jump(jump, cx)) {
                backend.set_footer_jump(None);
                backend.request_pending_jump(jump, cx);
            } else if let Some(child) = child_request {
                backend.children.select(Some(child));
            } else if let Some(request) = chat_request {
                backend.set_footer_jump(request.latest);
                backend.request_sidebar_session(request.catalog, request.route.as_deref(), sidebar_exposed, &self.content, window, cx);
            }
            backend.drain_sidebar_session(sidebar_exposed, &self.content, window, cx);
            if home && backend_visible && !chat_requested { backend.prepare_home(cx); }
            backend.project_sidebar(&self.sidebar, !marks_blocked && window.is_visible() && window.is_window_active() && !cx.has_active_drag(), cx);
        }
        let row_history = self.sidebar.update(cx, |view, _| view.take_row_task_history());
        if let Some(history) = row_history.filter(|_| !blocked && !marks_blocked && !chat_requested && !footer_selecting) {
            let source = self.resolve_row_task_history(&history.target.cwd, &history.route)
                .filter(|(source, _, _)| source == &history && source.target.session_path.as_deref().is_some_and(|path|
                    self.sidebar.read(cx).row_task_history_path_visible(&source.target.cwd, path)));
            if let Some((source, view, title)) = source && self.set_context_page(Some(Destination::TaskHistory), window, cx) {
                let opened = view.update(cx, |view, cx| view.open_row_history(source.target, title, cx));
                if !opened { self.set_context_page(None, window, cx); }
            }
        }
        self.sync_workbench(window, cx);
        if refresh_current && let Some(backend) = &mut self.backend {
            backend.refresh_workbench(cx);
        } else if refresh_section.is_some() && self.settings_destination() == Some(Destination::Creation)
            && let Some(panel) = self.creation_panel(cx) {
            panel.update(cx, |pane, cx| pane.show(crate::creation::CreationPage::Settings, cx));
        }
        if self.context_page == Some(Destination::TaskHistory)
            && self.backend.as_ref().and_then(|b| b.workbench()).is_none_or(|view| !view.read(cx).task_route_current(cx))
        {
            self.context_page = None;
            self.context_scope = None;
            self.sync_workbench(window, cx);
        }
        // The context menu and project dialogs are mutually exclusive and
        // publish into the same measured optical popup slot.
        let history_preview_glass = self.graphics.borrow().history_preview_glass.clone();
        history_preview_glass.set(None);
        let session_menu_glass = self.graphics.borrow().session_menu_glass.clone();
        session_menu_glass.set(None);
        let row_menu = self.sidebar.update(cx, |view, cx| view.row_menu_overlay(&session_menu_glass, window, cx));
        if row_menu.is_some() { self.content.update(cx, |view, cx| view.dismiss_slash(window, cx)); }
        let chat_pane = self.sync_chat_page(window, cx);
        let bot_directory = chat_pane == ChatPane::BotDirectory;
        let auth_visible = self.auth_surface_visible(window, cx);
        if let Some(backend) = &mut self.backend {
            backend.set_auth_surface(auth_visible, cx);
            if auth_visible && let Some(provider) = slash_auth {
                backend.open_slash_auth(provider.as_deref(), cx);
            }
            let forced = self.graphics.borrow().preferences.forced_colors;
            backend.auth_panel().update(cx, |panel, cx| panel.set_forced_colors(forced, cx));
            backend.project_auth(cx);
            self.content.update(cx, |view, cx| view.project_child(&backend.children, window, cx));
            if chat_pane == ChatPane::Conversation && backend.children.selected.is_none() {
                let route = backend.chat_route().unwrap_or_default().to_owned();
                backend.project_chat(&self.content, &route, cx);
            }
            if !backend_visible {
                self.content.update(cx, |view, _| view.retire_history_images(window));
            }
        }
        self.sync_inline_references(false, window, cx);
        let media_visible = self.backend_media_visible(window, cx);
        let forced = self.graphics.borrow().preferences.forced_colors;
        let media_glass = self.graphics.borrow().media_glass.clone();
        media_glass.set(None);
        let media_overlay = self.media_dialog.as_ref().and_then(|dialog| dialog.update(cx, |view, cx| {
            view.set_appearance(forced, reduced, cx);
            if !media_visible { view.retire(window, cx); }
            view.render_overlay(window, cx)
        }));
        let history_overlays_allowed = !self.sidebar_child_open() && self.context_page.is_none() && !marks_blocked && row_menu.is_none()
            && dialog.is_none() && picker_overlay.is_none() && media_overlay.is_none();
        self.content.read(cx).history_preview_allowed().set(history_overlays_allowed);
        let terminal_input = !blocked && window.is_window_active() && !cx.has_active_drag()
            && gpui_base::active_focus_trap(window, cx).is_none();
        self.sync_terminal_surface(terminal_input, window, cx);
        // Reuse the existing single-page host. The underlying Dock selection and layout stay parked.
        let destination = self.settings_destination();
        let body = destination.and_then(|_| self.backend.as_ref()?.workbench()).cloned();
        let reserve = px(crate::topbar::TOPBAR_HEIGHT);
        let panels = self.dock.projection().panels();
        let chat_inset = dock_view::chat_topbar_inset(&panels, reserve);
        let topbar_inset = if oneiron && !forced && !home && self.context_page.is_none() && destination != Some(Destination::Creation)
            && window.viewport_size().height > reserve && (self.settings_open || chat_inset > px(0.) && !bot_directory)
        { reserve } else { px(0.) };
        let content_inset = if self.settings_open { topbar_inset }
            else { dock_view::chat_topbar_inset(&panels, topbar_inset) };
        // Only its top-row Chat viewport extends to the window top.
        // Editor preedit can block workspace navigation while the editor still owns the light.
        let corner_blocked = bot_directory || marks_blocked || row_menu.is_some() || self.workbench_child_open(cx)
            || !self.dock_page_exposed(TabId::Chat, window);
        // All admitted routes converge here, including sidebar/slash navigation
        // and keyboard activation. Moving the retained page layout keeps its
        // editor, glass and input bounds in the same current-frame coordinates.
        let page = if let Some(page) = self.context_page { super::page_motion::Page::Context(page) }
            else if self.settings_open { super::page_motion::Page::Settings(sidebar.borrow().section) }
            else if let Some(page) = creation { super::page_motion::Page::Creation(page) }
            else if home { super::page_motion::Page::Home }
            else if self.topbar.read(cx).selected_tab() == TabId::Chat {
                if bot_target { super::page_motion::Page::Bot } else { super::page_motion::Page::Chat }
            } else { super::page_motion::Page::Tab(self.topbar.read(cx).selected_tab()) };
        let viewport = window.viewport_size();
        let geometry = (viewport.width.as_f32().to_bits(), viewport.height.as_f32().to_bits(), window.scale_factor().to_bits());
        let motion_admitted = eligible && window.is_visible() && !reduced && !forced
            && !cx.has_active_drag() && !self.dock.resizing()
            && (full_page || self.context_page.is_some() || self.dock.projection().dividers().is_empty());
        let page_order = match page {
            super::page_motion::Page::Tab(TabId::Memory) => 2,
            super::page_motion::Page::Tab(TabId::BotStatus) => 3,
            super::page_motion::Page::Chat | super::page_motion::Page::Tab(_) =>
                (if creation_available { 11 } else { 4 }) + self.topbar.read(cx).selected_slot(),
            _ => page.order(),
        };
        let (page_offset, workspace_moving) = self.page_motion.advance_in_order(page, page_order,
            self.graphics.borrow().started.elapsed().as_secs_f64(), motion_admitted, geometry);
        let appearance = self.settings_destination() == Some(Destination::Appearance);
        let palette = if forced { crate::theme::NativePalette::Contrast } else {
            self.settings_metadata.as_ref().and_then(|m| m.palette()).unwrap_or_default()
        };
        if appearance { self.schedule_gallery(window, cx); }
        let tuning = appearance && settings_allowed && !self.workbench_child_open(cx);
        self.opening_editor.update(cx, |editor, cx| editor.sync(tuning, palette, cx));
        let mut graphics = self.graphics.borrow_mut();
        if !tuning && graphics.slider.is_some() { graphics.cancel_panel(); }
        self.graphics_settings.update(cx, |view, cx| {
            view.sync(appearance.then(|| graphics.appearance_values()).flatten(), graphics.settings_notice(),
                palette, tuning, content_inset, cx);
        });
        drop(graphics);
        let opening = self.opening_overlay(home);
        let (hidden, page_moving, status_moving) = self.content.update(cx, |view, cx| {
            if appearance { view.set_wallpaper_palette(palette, cx); }
            view.set_hosted_page_motion();
            view.set_topbar_inset(content_inset, cx);
            view.set_composer_corner_blocked(corner_blocked, cx);
            // High contrast already substitutes its own non-optical status cues.
            view.set_ui_lights_enabled(ui_lights || forced);
            view.advance_page(full_page, title, body, window, reduced, false, cx)
        });
        {
            let mut g = self.graphics.borrow_mut();
            g.composer_hidden = hidden;
            g.project_picker_open = project_picker_open || file_open;
            g.advance_attachment(window);
            g.page_animating = page_moving || workspace_moving || (opening.is_some() && window.is_visible());
            g.status_animating = status_moving;
        }
        // Keyboard activation can stay on the same Settings button to close it.
        // Pointer entry and an empty focus still use the existing Settings fallback.
        if self.settings_open && eligible && (window.focused(cx).is_none()
            || entered && !self.topbar.read(cx).settings_button_focused(window)) {
            window.focus(&self.panel_focus, cx);
        } else if eligible { self.route_unfocused_workspace(window, cx); }
        schedule_tick(window, &self.graphics, cx.entity_id());
        let graphics = self.graphics.clone();
        let down = cx.listener(Self::down);
        let cancel_search = self.backend.as_ref().filter(|b| b.searching())
            .map(|_| cx.listener(|this, _: &gpui::ScrollEvent, _, cx| this.cancel_keyword(cx)));
        let divider_move = cx.listener(Self::divider_move);
        let divider_up = cx.listener(Self::divider_up);
        let exit = cx.listener(|this, event: &MouseExitEvent, window, cx| {
            this.close_press = None;
            if this.dock.resizing() { this.divider_exit(event, window, cx); }
            else if this.graphics.borrow().dock_close_lights.get().iter().any(Option::is_some) {
                cx.notify();
            }
        });
        let (move_dock, up_dock) = (self.dock.clone(), self.dock.clone());
        let (forced, now, divider_glass, close_lights) = {
            let g = self.graphics.borrow();
            (g.preferences.forced_colors, g.started.elapsed().as_secs_f64(), g.divider_glass.clone(), g.dock_close_lights.clone())
        };
        let ghost = (self.context_page.is_none()).then(|| self.topbar.read(cx).preview(window)).flatten();
        let workbench = self.backend.as_ref().and_then(|backend| backend.workbench()).cloned();
        let palette = if forced { crate::theme::NativePalette::Contrast } else { Default::default() };
        let recents = if home { self.oneiron_recent_panel(!blocked, reduced, forced, window, cx) }
            else { self.oneiron_recents = Default::default(); None };
        let main = if let Some(page) = self.context_page {
            let back = match page {
                Destination::TaskHistory => "返回会话列表",
                _ => "返回对话",
            };
            div().size_full().flex().overflow_hidden()
                .when(page != Destination::Archive && !self.workbench_child_open(cx), |el| el.child(div().p_2().flex_shrink_0().child(
                    crate::workbench_controls::button("context-page-back", back, palette)
                        .disabled(!self.workbench_overlay_clear(window, cx))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.context_page == Some(page) { this.set_context_page(None, window, cx); }
                        })),
                )))
                .child(div().flex_1().min_w_0().min_h_0().overflow_hidden().children(workbench))
        } else {
            let metrics = (!full_page && !self.sidebar_child_open() && self.dock.pane_visible(TabId::Status)).then(|| {
                let global = self.global_stats && workbench.is_some();
                let body = if let Some(view) = workbench.as_ref().filter(|_| global) {
                    view.read(cx).usage().into_any_element()
                } else {
                    self.backend.as_ref().map(|b| b.run_summary(palette))
                        .unwrap_or_else(|| crate::run_metrics::Summary { palette, ..Default::default() }).render(window, cx)
                };
                let Some(_) = workbench else { return body; };
                let enabled = !blocked && self.workbench_overlay_clear(window, cx);
                let label = if global { "返回会话统计" } else { "全局统计" };
                let id = "stats-switch";
                let switch = crate::p4_models::panel_style::action(id, label, enabled, 0, palette, window, cx)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.dock_page_exposed(TabId::Status, window) && this.workbench_overlay_clear(window, cx) {
                            this.global_stats = !global;
                            cx.notify();
                        }
                    }));
                div().size_full().flex().flex_col()
                    .child(div().flex().flex_none().justify_end().px_3().pt_2().child(switch))
                    .child(div().flex_1().min_h_0().child(body)).into_any_element()
            });
            let surfaces = dock_view::PaneSurfaces {
                bots: workbench.as_ref().filter(|_| bot_directory).map(|view| view.read(cx).bots.clone()),
                memory: workbench.as_ref().map(|view| view.read(cx).memory.clone()),
                bot_status: workbench.as_ref().map(|view| view.read(cx).bot_status.clone()),
                creation: workbench.as_ref().map(|view| view.read(cx).creation_panes()).unwrap_or_default(),
                tasks: workbench.as_ref().map(|view| view.read(cx).tasks()),
                metrics,
                terminal: Some(self.terminal_pane()),
                git: workbench.as_ref().map(|view| view.read(cx).git()),
            };
            let workspace = dock_view::workspace(&self.dock, self.content.clone(), surfaces,
                dock_view::WorkspaceStyle { settings: full_page, forced, visible: window.is_visible(), enabled: !blocked, reduced, now, oneiron, topbar_inset, ui_lights },
                &divider_glass, &close_lights, &mut self.divider_focus, cx);
            div().relative().size_full().flex().flex_col().child(workspace).children(recents)
        };
        let sidebar_mounted = !home && (self.settings_open || !self.dock.creation_only());
        self.sidebar.update(cx, |view, cx| view.set_mounted(sidebar_mounted, window, cx));
        if !sidebar_mounted { self.graphics.borrow().session_card_glass.borrow_mut().clear(); }
        // One pair of Topbar markers spans only the panes that scroll behind 3003.
        // The sidebar stays outside page motion, including when both panes replay.
        let bar = graphics.borrow().topbar.clone();
        let side = (oneiron && sidebar_mounted).then(|| div().flex_none().h_full().child(self.sidebar.clone()));
        let side_replay = side.is_some() && !forced && window.viewport_size().height > reserve
            && self.sidebar.read(cx).show_sessions();
        let main_replay = topbar_inset > px(0.);
        let replay = |child: gpui::Div| ReplayBody {
            child: child.into_any_element(), bar: bar.clone(), enabled: side_replay || main_replay,
        };
        let main = div().flex_1().min_w_0().h_full()
            .when(oneiron, |el| el.pt(reserve - topbar_inset))
            .child(super::page_motion::viewport(main.into_any_element(), page_offset));
        let row = div().flex().flex_1().min_h_0();
        let row = match (side, side_replay, main_replay) {
            (Some(side), true, true) => replay(row.child(side).child(main)).into_any_element(),
            (Some(side), true, false) => row.child(replay(side)).child(main).into_any_element(),
            (side, _, _) => row.children(side).child(replay(main)).into_any_element(),
        };
        // Explicit media keeps its original flow and full-height rail. For
        // Oneiron the same nav Entity paints after the sharp-removal span.
        let surface = div().size_full().flex()
            .when(!oneiron && sidebar_mounted, |el| {
                el.child(media_sidebar(self.sidebar.clone(), graphics.borrow().sidebar_glass.clone()))
            })
            .child(div().flex().flex_col().flex_1().min_w_0().h_full()
                .children((!oneiron).then(|| self.topbar.clone()))
                .child(row));
        let bottom_owner = cx.weak_entity();
        let bottom_glass = graphics.borrow().history_bottom_glass.clone();
        bottom_glass.set(None);
        let show_bottom = self.backend.is_some() && backend_visible && !home && history_overlays_allowed;
        if !show_bottom { self.history_bottom_hover = None; }
        let bottom = show_bottom.then(|| canvas(move |_, window, cx| {
            let owner = bottom_owner.clone();
            let root = bottom_owner.upgrade()?;
            // Canvas prepaint follows the conversation subtree, so a resize,
            // composer growth or interaction panel uses the current frame's clip.
            root.update(cx, |this, cx| this.history_bottom_control(window, cx, owner, palette))
        }, |_, control, window, cx| {
            if let Some(mut control) = control { control.paint(window, cx); }
        }).absolute().inset_0().size_full());
        let dialog = dialog.or_else(|| self.session_overlay(window, cx));
        let capture_popup = Renderer::FOREGROUND_TRANSCRIPT_OPTICS && oneiron && !forced && eligible;
        let popup_bounds = [&project_glass, &media_glass, &session_menu_glass, &history_preview_glass, &bottom_glass];
        let popup_start = capture_popup.then(|| popup_replay_barrier(popup_bounds, &graphics.borrow().deferred_glass, bar.clone(), false));
        let popup_end = capture_popup.then(|| popup_replay_barrier(popup_bounds, &graphics.borrow().deferred_glass, bar, true));
        // Menus and dialogs can cover the topbar. Include its sharp controls
        // in their source, but keep the history button below the topbar.
        let (popup_end, dialog_end) = if row_menu.is_some() || dialog.is_some() || picker_overlay.is_some() || media_overlay.is_some() {
            (None, popup_end)
        } else { (popup_end, None) };
        let nav = oneiron.then(|| div().absolute().left(px(0.)).right(px(0.)).top(px(0.)).child(self.topbar.clone()));
        let mut workspace = div().id("glass-workspace").relative().size_full().track_focus(&self.panel_focus)
            .font_family(self.ui_font.clone());
        workspace.text_style().font_fallbacks = Some(self.emoji_fonts.clone());
        // GPUI dispatches key bindings before raw KeyDown capture. Capture the
        // stock Input Paste action (Ctrl+V) upstream of Textarea's handler.
        #[cfg(target_os = "linux")]
        let workspace = workspace.capture_action(cx.listener(Self::composer_paste));
        let light_prepaint = lights_need_prepaint.then(|| graphics.clone());
        let opening_editor = self.opening_editor.clone();
        let workspace = workspace.key_context(if tab_keys { "PionGlassWorkspace PionGlassTabKeys" } else { WORKSPACE_KEYS })
            .when(self.backend.is_some(), |workspace| workspace.capture_key_down(cx.listener(
                |this: &mut Self, event: &KeyDownEvent, window, cx| {
                    let Some(control) = WindowControl::for_key(&event.keystroke) else { return; };
                    if event.prefer_character_input { return; }
                    cx.stop_propagation(); // Keep the window chord out of the editor and terminal.
                    if !event.is_held && this.window_control_allowed(window, cx) {
                        control.request(window);
                    }
                },
            )))
            .capture_key_down(cx.listener(Self::key))
            .capture_any_mouse_up(cx.listener(|this: &mut Self, _, window, cx| {
                if this.backend.is_some() { cx.defer_in(window, |this, window, cx| this.sync_inline_references(true, window, cx)); }
            }))
            .child(canvas(move |_, _, _| {
                // The underlay runs after the retained producers in this tree
                // have measured and painted with the new switch value.
                if let Some(graphics) = &light_prepaint { graphics.borrow_mut().lights_need_prepaint = false; }
            }, move |_, _, window, _| {
                // Window capture precedes child hitboxes even when a tab
                // Button or an occluding layer owns the hovered hitbox.
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture { down(event, window, cx); }
                });
                if let Some(cancel) = cancel_search {
                    window.on_mouse_event(move |event: &gpui::ScrollEvent, phase, window, cx| {
                        if phase.capture() { cancel(event, window, cx); }
                    });
                }
                // Like the topbar gesture, a divider grab owns these packets
                // across hitboxes.
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && move_dock.resizing() { divider_move(event, window, cx); }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && up_dock.resizing() { divider_up(event, window, cx); }
                });
                window.on_mouse_event(move |event: &MouseExitEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture { exit(event, window, cx); }
                });
                crate::controls::slider::capture_slider(window, move |input, cx| {
                    if opening_editor.read(cx).dragging() {
                        opening_editor.update(cx, |editor, cx| editor.slide(input, cx))
                    } else { graphics.borrow_mut().slide(input) }
                });
            }).absolute().inset_0().size_full())
            .children(popup_start)
            .child(surface)
            .children(popup_end)
            // The button receives the transcript; its own glyph stays sharp.
            .children(bottom)
            .children(nav)
            .children(ghost)
            .children(dialog_end)
            .children(row_menu)
            .children(dialog)
            .children(picker_overlay)
            .children(media_overlay)
            .children(opening);
        let g = self.graphics.borrow();
        g.content_glass.borrow_mut().lighting = ui_lights && eligible;
        content_glass::collect(workspace, g.content_glass.clone(), g.collect_content_glass(window)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn topbar_chrome_and_drag_ghost_paint_between_history_and_dialog_barriers() {
        let root = include_str!("root_render.rs");
        let stack = root.split_once(".children(popup_start)").unwrap().1.split_once(".children(media_overlay)").unwrap().0;
        let order = [".children(popup_end)", ".children(bottom)", ".children(nav)", ".children(ghost)", ".children(dialog_end)", ".children(row_menu)", ".children(dialog)"];
        assert!(order.map(|entry| stack.find(entry).unwrap()).windows(2).all(|pair| pair[0] < pair[1]));
    }
}
