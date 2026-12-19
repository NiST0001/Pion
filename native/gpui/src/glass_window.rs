//! GPUI owns the window, input/IME and presentation; raytrace supplies the material.
use std::{cell::{Cell, RefCell}, collections::BTreeMap, future::{Future, poll_fn}, path::PathBuf,
    pin::{Pin, pin}, rc::Rc, sync::Arc, task::Poll, time::{Duration, Instant}};
use gpui::{prelude::*, div, px, size, App, Bounds, Context, Entity, FocusHandle, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    Size, Window, WindowBounds, WindowOptions};
use gpui_wgpu::{DeviceErrorState, wgpu};
use pion_raytrace_lab::{appearance::SettingsSnapshot, glass_surface::{ChatGlassSurface, GlassSurface}, panel::{Control, PanelEdit},
    preferences::Preferences, renderer::{RenderOptions, Renderer}};
use pion_ui::effects::motion::MotionClock;

mod appearance;
pub(crate) mod clipboard_attachment;
mod composer_media;
#[cfg(not(target_os = "linux"))]
mod desktop_keys;
mod frame_clock;
mod graphics_frame;
mod graphics_settings;
mod history_bottom_style;
mod keyboard;
mod navigation;
mod owner_pump;
#[cfg(test)]
use owner_pump::wait_for_owner_pump;
mod subscriptions;
mod dividers;
mod oneiron_home;
mod page_motion;
pub(crate) mod project_picker;
pub(crate) mod session_dialog;
mod replay_layout;
mod reflection_task;
mod root_render;
mod shutdown;
mod sidebar_host;
mod startup;

use frame_clock::SvgFrames;
use graphics_frame::{AcceptedUnderlay, LayoutInputs};
use sidebar_host::ChatPane;
#[cfg(test)]
use sidebar_host::sync_chat_page;

use crate::{background_image::DecodedBackground, background_video::{VideoConfig, VideoFrame, VideoSource}, composer_view::{AttachmentControl, ComposerBounds, MainView}, controls::GlassButtonState, system::{file_picker::{LocalFilePicker, Picker}, ui_preferences::Store}};

use crate::{backend_chat::Selection, backend_interactions::{InlineReferenceRequest, InteractionPanel, InteractionRequest, WorkspaceAction, WorkspaceRequest},
    backend_models::{ModelAction, ModelSearch}, backend_workspace, media_dialog::MediaDialog};
use crate::chat_view::{ChatFrameState, OverlayGlass};
use crate::opening;
use crate::controls::{content_glass, slider::SliderInput};
use crate::dot_background::{PreparedBackground, WallpaperSettings};
use crate::sidebar::{NewDraftIntent, SidebarShared, SidebarState, SidebarView};
use crate::business_workbench::{BusinessScope, Destination};
use crate::creation::CreationPanel;
use pion_native_dev::{agent_client::HistoryWakeReceiver, conversation_state::ConversationTarget};
use crate::topbar::{OneironNav, TabId, TopbarShared, TopbarState, TopbarView};
use crate::{dock_host::DockHandle, dock_view, workspace_dock::Edge};

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct RowTaskHistory {
    pub(crate) route: String,
    pub(crate) target: ConversationTarget,
    scope: BusinessScope,
}

pub(crate) type SessionCards = Rc<RefCell<Vec<(ChatGlassSurface, pion_raytrace_lab::glass_surface::GlassPose)>>>;
type Graphics = Rc<RefCell<GraphicsState>>;
struct GraphicsState {
    renderer: Option<Renderer>,
    gpu_watch: Option<gpui::Task<()>>,
    gpu_paused: Option<Rc<Cell<bool>>>,
    window: Option<gpui::AnyWindowHandle>,
    background: Option<DecodedBackground>,
    wallpaper_settings: WallpaperSettings,
    oneiron: bool,
    pending_wallpaper: Option<PreparedBackground>,
    svg: Option<SvgFrames>,
    svg_task_running: bool,
    video: Option<VideoSource>,
    pending_video: Option<VideoFrame>,
    video_has_frame: bool,
    video_frame_reports: u8,
    tick_pending: bool,
    gpu_errors: Option<Arc<DeviceErrorState>>,
    gpu_device: Option<wgpu::Device>,
    gpu_identity_changed: bool,
    registration_error: Option<Rc<RefCell<Option<String>>>>,
    error_generation: u64,
    error: Option<String>,
    format: Option<wgpu::TextureFormat>,
    bounds: ComposerBounds,
    chat_frame: ChatFrameState,
    content_glass: content_glass::Frame,
    divider_glass: dock_view::DividerGlass,
    dock_close_lights: dock_view::DockCloseLights,
    project_glass: OverlayGlass,
    project_picker_open: bool,
    media_glass: OverlayGlass,
    history_bottom_glass: OverlayGlass,
    selected_session_glass: OverlayGlass,
    session_card_glass: SessionCards,
    session_menu_glass: OverlayGlass,
    history_preview_glass: OverlayGlass,
    deferred_glass: replay_layout::DeferredGlass,
    composer_hidden: bool,
    page_animating: bool,
    status_animating: bool,
    static_wallpaper: bool,
    underlay: AcceptedUnderlay,
    layout_inputs: LayoutInputs,
    attachment: AttachmentControl,
    picker: Picker,
    sidebar: SidebarState,
    sidebar_glass: Rc<Cell<Option<GlassSurface>>>,
    topbar: TopbarState,
    logical_size: (u32, u32),
    scale: f32,
    active: bool,
    paused: bool,
    closing: bool,
    finished: bool,
    reported_frame: bool,
    startup_probe: Option<Instant>,
    started: Instant,
    clock: MotionClock,
    preferences: Preferences,
    options: RenderOptions,
    lights_need_prepaint: bool,
    slider: Option<graphics_settings::Drag>,
    ui_store: Store,
    ui_store_ready: bool,
    ui_save_error: Option<String>,
    panel_edit_notice: Option<&'static str>,
    drag_snapshot: Option<SettingsSnapshot>,
    pending_reflections: Option<reflection_task::Pending>,
    reflection_task: Option<gpui::Task<()>>,
}
impl GraphicsState {
    fn apply(&mut self, edit: Option<PanelEdit>) -> bool {
        if self.closing || self.error.is_some() { return false; }
        let Some(edit) = edit else { return false; };
        if let Some(error) = self.observe_startup_error() {
            self.fail(error);
            return false;
        }
        self.panel_edit_notice = None;
        match self.defer_reflection_edit(edit) {
            Ok(true) => return false,
            Ok(false) => {}
            Err(error) => { self.fail(error); return false; }
        }
        self.settle_clock();
        if self.error.is_some() { return false; }
        if edit.control == Control::Paused {
            self.paused = edit.value > 0.5;
        }
        if edit.control == Control::Defaults && self.renderer.as_ref().is_some_and(|r| r.selected_target() == 0) { self.paused = false; }
        if let Some(renderer) = &mut self.renderer {
            let result = renderer.apply_panel_edit(edit);
            self.sync_render_options();
            // Check the shared device's error owner before callers can save the edit.
            if let Some(error) = result.err().or_else(|| self.observe_startup_error()) { self.fail(error); }
        }
        self.settle_clock();
        self.error.is_none()
    }
    fn sync_render_options(&mut self) {
        let Some(renderer) = &self.renderer else { return; };
        let previous = std::mem::replace(&mut self.options, renderer.render_options());
        let lights_changed = previous.ui_lights != self.options.ui_lights;
        let lighting_changed = lights_changed || previous.glass_reflections != self.options.glass_reflections;
        if lighting_changed {
            self.underlay = AcceptedUnderlay::default();
        }
        if lighting_changed { self.layout_inputs.retire_lighting(); }
        if lights_changed && !self.preferences.forced_colors {
            self.lights_need_prepaint = true;
            self.topbar.borrow_mut().lights.clear();
            self.sidebar.borrow_mut().lights.clear();
            let mut chat = self.chat_frame.borrow_mut();
            chat.status_lights.clear();
            chat.history_mark_lights.clear();
            self.dock_close_lights = Default::default();
        }
    }
    fn snapshot(&self) -> Option<SettingsSnapshot> {
        self.renderer.as_ref().map(|renderer| renderer.settings_snapshot(self.paused))
    }
    fn save_confirmed(&mut self) {
        if !self.ui_store_ready || self.ui_store.disabled() || self.error.is_some() || self.drag_snapshot.is_some() { return; }
        if let Some(snapshot) = self.snapshot() {
            match self.ui_store.save(&snapshot) {
                Ok(()) => self.ui_save_error = None,
                Err(error) => { eprintln!("[oneiron-native] UI preferences save: {error}"); self.ui_save_error = Some(error); }
            }
        }
    }
    fn finish_panel_drag(&mut self, committed: bool) {
        let Some(before) = self.drag_snapshot.take() else { return; };
        let changed = self.snapshot().as_ref() != Some(&before);
        if !committed && changed && !self.closing && self.error.is_none() {
            // Restore the original sparse snapshot on cancelled gestures.
            if let Some(error) = self.observe_startup_error() { self.fail(error); }
            else {
                self.settle_clock();
                if self.error.is_none() {
                    self.paused = before.globals.iter().any(|edit| edit.control == Control::Paused && edit.value > 0.5);
                    if let Some(renderer) = &mut self.renderer {
                        let result = renderer.restore_settings(&before);
                        self.sync_render_options();
                        if let Some(error) = result.err().or_else(|| self.observe_startup_error()) { self.fail(error); }
                    }
                    self.settle_clock();
                }
            }
        }
        if committed && (changed || self.ui_save_error.is_some()) { self.save_confirmed(); }
        self.finish_reflections();
    }
    fn cancel_panel(&mut self) {
        self.slider = None;
        self.finish_panel_drag(false);
    }
    fn fail(&mut self, error: String) {
        self.content_glass.borrow_mut().retire();
        if self.error.is_none() {
            eprintln!("[oneiron-native] graphics stopped: {error}"); self.error = Some(error);
            self.cancel_panel();
        }
    }
}

const WORKSPACE_KEYS: &str = "PionGlassWorkspace";
const TAB_KEYS: &str = "PionGlassTabKeys";

pub(super) fn workspace_tab_bindings() -> Vec<gpui::KeyBinding> {
    ["tab", "shift-tab"].into_iter().flat_map(|key| {
        // GPUI resolves bindings before raw capture. Suppress Root focus
        // traversal, leaving Input's deeper Tab bindings intact and the
        // terminal grid's raw Tab handlers reachable.
        [TAB_KEYS, "PionTerminal"].map(|context| {
            gpui::KeyBinding::new(key, gpui::NoAction, Some(context))
        })
    }).chain([
        gpui::KeyBinding::new("ctrl-c", gpui::NoAction, Some("PionTerminal")),
        #[cfg(target_os = "macos")]
        gpui::KeyBinding::new("cmd-c", gpui::NoAction, Some("PionTerminal")),
        #[cfg(target_os = "macos")]
        gpui::KeyBinding::new("ctrl-c", gpui_base::input::Copy, Some("Input")),
        #[cfg(target_os = "macos")]
        gpui::KeyBinding::new("ctrl-x", gpui_base::input::Cut, Some("Input")),
        #[cfg(target_os = "macos")]
        gpui::KeyBinding::new("ctrl-v", gpui_base::input::Paste, Some("Input")),
    ])
    .chain([TAB_KEYS, "PionGlassTabKeys > Input"].map(|context| {
        gpui::KeyBinding::new("ctrl-tab", gpui::NoAction, Some(context))
    })).chain(std::iter::once(gpui::KeyBinding::new(
        "ctrl-tab", gpui::NoAction, Some("PionProjectSearch > Input"),
    ))).chain(["up", "down", "enter", "tab", "escape"].into_iter().map(|key| {
        // The measured command popup adds this ancestor only to a live editor.
        gpui::KeyBinding::new(key, gpui::NoAction, Some("PionSlashActive > Input"))
    })).chain(std::iter::once(gpui::KeyBinding::new("tab", gpui::NoAction, Some("OneironQueueInput > Input"))))
    .chain(["up", "down", "left", "right", "enter"].into_iter().map(|key| {
        gpui::KeyBinding::new(key, gpui::NoAction, Some("PionModelGrid > Input"))
    })).chain(["escape", "tab", "shift-tab"].into_iter().flat_map(|key| {
        [crate::backend_interactions::MODEL_KEYS, "PionModelDrawer > Input", "OneironProjectManager", "OneironProjectManager > Input"].map(|context|
            gpui::KeyBinding::new(key, gpui::NoAction, Some(context)))
    })).collect()
}

pub(super) fn workspace_tab_press(stroke: &gpui::Keystroke, window: &Window) -> bool {
    let mods = stroke.modifiers;
    stroke.key == "tab" && !mods.control && !mods.alt && !mods.platform && !mods.function
        && !window.context_stack().iter().any(|c| c.contains("Input") || c.contains("PionTerminal"))
}

pub(super) fn dispatch_topbar_shortcut(owner: &Entity<TopbarView>, event: &KeyDownEvent, tab: bool, blocked: bool,
    window: &mut Window, cx: &mut App,
) {
    let handled = owner.update(cx, |view, cx| {
        view.set_input_guard(blocked, window, cx);
        !blocked && view.shortcut(event, window, cx)
    });
    // Own admitted Tab packets, including repeat/blocked ones; do not let
    // them fall through to a second navigation or GPUI focus traversal.
    if handled || tab {
        window.prevent_default();
        cx.stop_propagation();
    }
}

fn dock_request_tab(request: &crate::business_wire::BusinessRequest) -> Option<TabId> {
    match request.params["domain"].as_str()? {
        "tasks" if request.params["operation"] == "edit" => Some(TabId::Tasks),
        "git" if crate::p4_git::history_request(request) => Some(TabId::GitTree),
        "git" => Some(TabId::Review),
        _ => None,
    }
}

fn is_chat_mode_chord(stroke: &gpui::Keystroke) -> bool {
    let mods = stroke.modifiers;
    stroke.key == "tab" && mods.control && !mods.shift && !mods.alt && !mods.platform && !mods.function
}

fn is_chat_mode_press(event: &KeyDownEvent) -> bool {
    !event.is_held && !event.prefer_character_input && is_chat_mode_chord(&event.keystroke)
}

fn keyword_step(stroke: &gpui::Keystroke) -> Option<bool> {
    let stroke = pion_native_dev::shortcuts::local_key(stroke);
    let mods = stroke.modifiers;
    (stroke.key.eq_ignore_ascii_case("n") && !mods.control && !mods.platform && !mods.alt && !mods.function)
        .then_some(mods.shift || stroke.key == "N")
}

fn init_workspace_keys(cx: &mut App) {
    cx.bind_keys(workspace_tab_bindings());
    #[cfg(not(target_os = "linux"))]
    desktop_keys::install(cx);
    // GPUI's no-focus dispatch starts above the workspace. Bridge that
    // case, plus F12 from an outer overlay, only for this window root type.
    cx.intercept_keystrokes(|event, window, cx| {
        let Some(root) = RootView::for_window(window, cx) else { return; };
        if pion_native_dev::shortcuts::capture(&event.keystroke, window, cx) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        #[cfg(not(target_os = "linux"))]
        if desktop_keys::remap(event, &root, window, cx) { return; }
        if root.read(cx).opening.is_some() {
            root.update(cx, |root, cx| root.skip_opening(window, cx));
            if matches!(event.keystroke.key.as_str(), "escape" | "enter" | "space") {
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
        }
        // Intercept before Textarea bindings, including keys which never reach
        // raw capture. Ordinary input still reaches its original owner.
        if root.read(cx).backend.as_ref().is_some_and(|backend| backend.searching())
            && root.update(cx, |root, cx| root.keyword_key(&event.keystroke, window, cx)) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        #[cfg(not(target_os = "linux"))]
        if desktop_keys::capture_paste(event, &root, window, cx) { return; }
        // This legacy bridge has no repeat bit. Never admit a mode switch here.
        if is_chat_mode_chord(&event.keystroke) { return; }
        // Textarea's vertical movement is bound before raw capture. Consume only
        // an actual history step; otherwise keep the ordinary cursor movement.
        let key = &event.keystroke;
        if matches!(key.key.as_str(), "up" | "down") && !key.modifiers.modified() && !key.modifiers.shift
            && !key.modifiers.function && event.input_preference != gpui::InputPreference::CharacterInput
            && !event.context_stack.iter().any(|c| c.contains("PionSlashActive"))
            && root.update(cx, |root, cx| root.history_bottom_allowed(window, cx)
                && root.backend.as_mut().is_some_and(|backend|
                    backend.recall_input(key.key == "up", &root.content, window, cx))) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        let outside = !event.context_stack.iter().any(|context| context.contains(WORKSPACE_KEYS));
        if !outside || (window.focused(cx).is_some() && event.keystroke.key != "f12") { return; }
        let event = KeyDownEvent {
            keystroke: event.keystroke.clone(), is_held: false,
            prefer_character_input: event.input_preference == gpui::InputPreference::CharacterInput,
        };
        root.update(cx, |root, cx| root.key(&event, window, cx));
    }).detach();
}

pub(super) struct RootView {
    terminal: Entity<crate::terminal_pane::TerminalPane>,
    content: Entity<MainView>,
    sidebar: Entity<SidebarView>,
    topbar: Entity<TopbarView>,
    dock: DockHandle,
    graphics: Graphics,
    graphics_settings: Entity<graphics_settings::GraphicsSettings>,
    opening: Option<(opening::Config, opening::Player)>,
    opening_editor: Entity<opening::Editor>,
    ui_font: gpui::SharedString,
    emoji_fonts: gpui::FontFallbacks,
    panel_focus: FocusHandle,
    panel_search_focus: Option<(ModelSearch, FocusHandle)>,
    divider_focus: BTreeMap<u8, FocusHandle>,
    divider_grab: Option<DividerGrab>,
    close_press: Option<(u8, TabId, u64, Point<Pixels>)>,
    settings_open: bool,
    global_stats: bool,
    oneiron_recents: oneiron_home::Recents,
    page_motion: page_motion::PageMotion,
    settings_metadata: Option<pion_native_dev::p7_display::Metadata>,
    context_page: Option<Destination>,
    slash_auth_provider: Option<Option<String>>,
    context_scope: Option<crate::business_wire::BusinessScope>,
    project_modal: Option<project_picker::ProjectModal>,
    session_modal: Option<session_dialog::SessionModal>,
    history_bottom_hover: Option<((u64, u64), pion_ui::animation::ScalarTransition)>,
    backend: Option<backend_workspace::Workspace>,
    clipboard_read: Option<gpui::Task<()>>,
    media_dialog: Option<Entity<MediaDialog<Selection>>>,
}

// The focus handle identifies the mounted input even if the same opening was remounted.
fn restore_f12_search_focus(panel_focus: &FocusHandle, saved: &mut Option<(ModelSearch, FocusHandle)>,
    window: &mut Window, cx: &mut App, current: impl FnOnce(&Window, &App) -> Option<(ModelSearch, FocusHandle)>,
) {
    if let Some(search) = saved.take() && panel_focus.is_focused(window) && current(window, cx).as_ref() == Some(&search) {
        window.focus(&search.1, cx);
    }
}

struct DividerGrab {
    focus: FocusHandle,
    viewport: Size<Pixels>,
    scale: f32,
}
impl DividerGrab {
    fn current(&self, window: &Window) -> bool {
        self.focus.is_focused(window) && self.viewport == window.viewport_size()
            && self.scale == window.scale_factor()
    }
}

impl RootView {
    pub(super) fn terminal_pane(&self) -> Entity<crate::terminal_pane::TerminalPane> { self.terminal.clone() }
    fn for_window(window: &Window, cx: &App) -> Option<Entity<Self>> {
        window.root::<gpui_base::Root>()??.read(cx).view().clone().downcast().ok()
    }

    // Recheck on release/motion and non-pointer Button activation. An unowned
    // topbar (or one replaced in this window) has no admission authority.
    pub(super) fn topbar_blocked(owner: &Entity<TopbarView>, window: &mut Window, cx: &mut App, admit: bool) -> bool {
        let Some(root) = Self::for_window(window, cx) else { return true; };
        root.update(cx, |root, cx| {
            root.topbar != *owner || root.topbar_navigation_blocked(window, cx, admit)
        })
    }

    fn window_control_allowed(&self, window: &Window, cx: &App) -> bool {
        if self.backend.is_none() || !window.is_window_active() || !window.is_visible() { return false; }
        {
            let graphics = self.graphics.borrow();
            let picker = graphics.picker.borrow();
            if graphics.closing || picker.is_busy() || picker.closing() { return false; }
        }
        !self.dock.resizing() && !cx.has_active_drag() && self.project_modal.is_none() && self.session_modal.is_none()
            && !self.sidebar.read(cx).project_dialog_open()
            && !self.media_dialog_open(cx) && !self.workbench_child_open(cx)
            && gpui_base::active_focus_trap(window, cx).is_none()
    }

    pub(super) fn topbar_window_control_allowed(owner: &Entity<TopbarView>, window: &Window, cx: &App) -> bool {
        Self::for_window(window, cx).is_some_and(|root| {
            let root = root.read(cx);
            root.topbar == *owner && !root.modal_context() && root.window_control_allowed(window, cx)
        })
    }

    pub(crate) fn workspace_fonts(window: &Window, cx: &App) -> Option<(gpui::SharedString, gpui::FontFallbacks)> {
        let root = Self::for_window(window, cx)?;
        let root = root.read(cx);
        Some((root.ui_font.clone(), root.emoji_fonts.clone()))
    }

    pub(crate) fn deferred_layer(window: &Window, cx: &App, corner: f32, menu: Option<pion_raytrace_lab::glass_surface::GlassPose>) -> Option<impl IntoElement + use<>> {
        let root = Self::for_window(window, cx)?;
        let graphics = root.read(cx).graphics.borrow();
        graphics.collect_content_glass(window).then(|| graphics.deferred_glass.layer(corner, menu))
    }

    fn auth_surface_visible(&self, window: &Window, cx: &App) -> bool {
        self.context_page.is_none() && self.settings_destination() == Some(Destination::Providers)
            && self.workbench_overlay_clear(window, cx)
    }

    fn resume_drawer_allowed(&self, window: &Window, cx: &App) -> bool {
        self.backend_input_allowed(window, cx) && {
            let g = self.graphics.borrow();
            let picker = g.picker.borrow();
            let sidebar = g.sidebar.borrow();
            !g.closing && !picker.is_busy() && !picker.closing()
                && sidebar.settings_request.is_none() && sidebar.pending_jump.is_none()
        }
    }

    fn backend_input_allowed(&self, window: &Window, cx: &App) -> bool {
        self.session_modal.is_none() && self.project_modal.is_none() && self.backend_media_visible(window, cx) && window.is_window_active() && !self.media_dialog_open(cx)
            && gpui_base::active_focus_trap(window, cx).is_none()
    }

    fn inline_references_allowed(&self, window: &Window, cx: &App) -> bool {
        self.backend_input_allowed(window, cx) && {
            let graphics = self.graphics.borrow();
            let picker = graphics.picker.borrow();
            !picker.is_busy() && !picker.closing()
        }
    }

    fn history_bottom_allowed(&self, window: &Window, cx: &App) -> bool {
        self.inline_references_allowed(window, cx) && !self.workbench_child_open(cx)
    }

    fn history_bottom_control(&mut self, window: &mut Window, cx: &mut App,
        root: gpui::WeakEntity<Self>, palette: crate::theme::NativePalette,
    ) -> Option<gpui::AnyElement> {
        if !self.history_bottom_allowed(window, cx) {
            self.history_bottom_hover = None;
            if let Some(backend) = &mut self.backend { backend.retire_history_bottom(false, &self.content, cx); }
            return None;
        }
        let Some(offer) = self.backend.as_ref().and_then(|b| b.history_bottom_offer(self.content.read(cx))) else {
            self.history_bottom_hover = None;
            return None;
        };
        let graphics = self.graphics.borrow();
        // The status drawer, including slash completion, belongs to the
        // floating Composer and contributes its single measured silhouette.
        let composer_top = graphics.bounds.borrow().as_ref().map(|composer| composer.bounds.top());
        let requests = graphics.deferred_glass.requests.face.get().and_then(replay_layout::popup_replay_bounds);
        let slot = history_bottom_style::slot(offer.clip, composer_top, requests);
        let now = graphics.started.elapsed().as_secs_f64();
        let forced = graphics.preferences.forced_colors;
        let immediate = graphics.preferences.reduced_motion || forced;
        let glass = graphics.history_bottom_glass.clone();
        drop(graphics);
        let Some(slot) = slot else {
            self.history_bottom_hover = None;
            return None;
        };
        let scope = (offer.selection, offer.gesture.scope);
        let hover_owner = root.clone();
        let hover = if offer.disabled || immediate {
            self.history_bottom_hover = None;
            0.
        } else {
            if self.history_bottom_hover.as_ref().is_none_or(|(owner, _)| *owner != scope) {
                self.history_bottom_hover = Some((scope, Default::default()));
            }
            let (_, fade) = self.history_bottom_hover.as_mut()?;
            if fade.active(now) { window.request_animation_frame(); }
            fade.sample(now)
        };
        let mut button = history_bottom_style::button(("return-to-history-bottom", offer.selection),
            palette, offer.disabled, forced, immediate, hover);
        if !offer.disabled && !immediate {
            button = button.on_hover(move |hovered, window, cx| {
                let _ = hover_owner.update(cx, |this, cx| {
                    let Some((_, fade)) = this.history_bottom_hover.as_mut().filter(|(owner, _)| *owner == scope) else { return; };
                    let now = this.graphics.borrow().started.elapsed().as_secs_f64();
                    fade.retarget(now, if *hovered { 1. } else { 0. }, if *hovered { 0.160 } else { 0.220 });
                    cx.notify();
                    window.refresh();
                });
            });
        }
        let button = button
            .capture_any_mouse_down(|event: &MouseDownEvent, window, _| {
                // Preserve the editor's caret and IME preedit on pointer
                // activation. Keyboard focus still uses the Button's default path.
                if event.button == MouseButton::Left { window.prevent_default(); }
            })
            .on_click(move |event, window, cx| {
                if !crate::controls::primary_activation(event) { return; }
                let _ = root.update(cx, |this, cx| {
                    if !this.history_bottom_allowed(window, cx)
                        || this.content.update(cx, |view, cx| view.navigation_blocked(window, cx, true)) { return; }
                    if let Some(backend) = &mut this.backend {
                        backend.return_to_history_bottom(&offer, &this.content, cx);
                        cx.notify();
                    }
                });
            });
        let mut control = div().relative().size_full().block_mouse_except_scroll()
            .children((!forced).then(|| crate::chat_view::overlay_glass_layer(&glass, history_bottom_style::DIAMETER * 0.5)))
            .child(button).into_any_element();
        use gpui::AvailableSpace::Definite;
        control.prepaint_as_root(slot.origin, gpui::size(Definite(slot.size.width), Definite(slot.size.height)), window, cx);
        Some(control)
    }

    fn sync_inline_references(&mut self, changed: bool, window: &mut Window, cx: &mut Context<Self>) {
        let allowed = self.inline_references_allowed(window, cx);
        let clipboard_visible = self.clipboard_surface_visible(window, cx);
        let paste_visible = allowed && clipboard_visible && !self.workbench_child_open(cx);
        if let Some(backend) = &mut self.backend {
            backend.recheck_slash_mode(allowed, &self.content, window, cx);
            if !paste_visible { backend.retire_rich_paste(); }
            backend.sync_inline_references(allowed, changed, &self.content, window, cx);
        }
    }

    fn route_unfocused_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Without a focus target GPUI sends raw down/up to its synthetic root,
        // and the global keystroke observer has no repeat bit. Use the existing
        // unstyled workspace handle only in the genuinely vacant, eligible case.
        if window.focused(cx).is_none()
            && (self.topbar.read(cx).selected_tab().creation().is_some() || self.content.read(cx).workspace_focus_available()) && !self.tab_input_blocked(window, cx, false) {
            window.focus(&self.panel_focus, cx);
        }
    }

    fn chat_mode_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !is_chat_mode_press(event) { return; }
        if self.settings_open || self.graphics.borrow().sidebar.borrow().settings_request == Some(true)
            || self.topbar_navigation_blocked(window, cx, true) { return; }
        if !self.leave_archive(window, cx) { return; }
        if self.switch_chat_mode(!self.sidebar.read(cx).bot_target(), window, cx) {
            self.dock.set_home(false);
            self.topbar.update(cx, |view, cx| view.select(TabId::Chat, window, cx));
            self.sync_chat_page(window, cx);
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn cancel_opening_drag(&self, cx: &mut App) {
        if self.opening_editor.read(cx).dragging() {
            self.opening_editor.update(cx, |editor, cx| editor.slide(SliderInput::Cancel, cx));
        }
    }

    fn skip_opening(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.opening = None;
        cx.notify();
        window.refresh();
    }

    fn down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.graphics.borrow().picker.borrow().pending().is_some() { return; }
        if self.opening.is_some() {
            self.skip_opening(window, cx);
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        self.cancel_keyword(cx);
        self.close_press = None;
        if event.button == MouseButton::Right && self.opening_editor.read(cx).dragging() {
            self.cancel_opening_drag(cx);
            cx.stop_propagation();
            return;
        }
        if event.button == MouseButton::Right && self.graphics.borrow().slider.is_some() {
            self.graphics.borrow_mut().cancel_panel();
            cx.stop_propagation();
            window.refresh();
            return;
        }
        if self.cancel_divider() { cx.notify(); window.refresh(); }
        let hits_tab = self.topbar.read(cx).hits_tab(event.position);
        let blocked = self.topbar_navigation_blocked(window, cx, hits_tab && event.button == MouseButton::Left);
        self.topbar.update(cx, |view, cx| {
            if view.cancel_gesture() { cx.notify(); window.refresh(); }
            view.set_input_guard(blocked, window, cx);
            if !blocked && !self.full_page() {
                view.activate_pane_at(event.position, window, cx);
            }
        });
        if hits_tab && blocked && event.button == MouseButton::Left
            && gpui_base::active_focus_trap(window, cx).is_none() {
            cx.stop_propagation();
        }
    }
}

fn terminal_has_workspace_focus(workspace: &FocusHandle, window: &Window, cx: &App) -> bool {
    // Focus can already name the editor before GPUI has a rendered dispatch tree.
    // Only a distinct, rendered descendant of the workspace can belong to its terminal pane.
    window.focused(cx).is_some_and(|focus| &focus != workspace && workspace.contains(&focus, window))
        && window.context_stack().iter().any(|context| context.contains(dock_view::TERMINAL_PANE_KEYS))
}

fn ms(duration: std::time::Duration) -> f64 { duration.as_secs_f64() * 1000. }

struct CloseGuard(Option<Box<dyn FnOnce()>>);
impl Drop for CloseGuard { fn drop(&mut self) { if let Some(close) = self.0.take() { close(); } } }

pub fn run_with_preferences(options: RenderOptions, preferences: Preferences, background: Option<DecodedBackground>, video: Option<VideoConfig>, ui_preferences: Option<PathBuf>, backend: Option<backend_workspace::Startup>, on_close: impl FnOnce() + 'static) -> Result<(), String> {
    let _close = CloseGuard(Some(Box::new(on_close)));
    let configured_workspace = backend.is_some();
    // The development launcher already allowlists PION_FRAME_PROFILE. Its `1`
    // setting remains the separate steady-frame profiler.
    let profile = std::env::var_os("PION_FRAME_PROFILE");
    let startup_probe = (profile.as_deref() == Some(std::ffi::OsStr::new("startup-once"))).then(Instant::now);
    if startup_probe.is_some() && (backend.is_some() || background.is_some() || video.is_some()) {
        return Err("startup-once requires diagnostics without business paths or media".into());
    }
    options.validate()?;
    if background.is_some() && video.is_some() { return Err("background image and video are mutually exclusive".into()); }
    let oneiron = background.is_none() && video.is_none();
    let video = video.map(VideoSource::start).transpose()?;
    let bounds: ComposerBounds = Rc::new(RefCell::new(None));
    let chat_frame = ChatFrameState::default();
    let attachment = Rc::new(RefCell::new(GlassButtonState::default()));
    let picker = Rc::new(RefCell::new(LocalFilePicker::default()));
    let sidebar_state = Rc::new(RefCell::new(SidebarShared::default()));
    let topbar_state = Rc::new(RefCell::new(TopbarShared::default()));
    let static_wallpaper = background.is_some();
    let ui_store = Store::open(ui_preferences);
    let shortcuts = ui_store.shortcuts();
    let opening_config = ui_store.opening();
    let (wallpaper_settings, wallpaper_error) = match ui_store.wallpaper() {
        Ok(settings) => (settings, None),
        Err(error) => (WallpaperSettings::default(), Some(format!("背景配置读取失败，原配置保留：{error}"))),
    };
    let graphics = Rc::new(RefCell::new(GraphicsState {
        status_animating: false, static_wallpaper, underlay: AcceptedUnderlay::default(), layout_inputs: LayoutInputs::default(),
        renderer: None, gpu_watch: None, gpu_paused: None, window: None, background, wallpaper_settings, oneiron, pending_wallpaper: None, svg: None, svg_task_running: false, video, pending_video: None, video_has_frame: false, video_frame_reports: 0, tick_pending: false, gpu_errors: None, gpu_device: None, gpu_identity_changed: false, registration_error: None, error_generation: 0, error: None, format: None,
        bounds: bounds.clone(), chat_frame: chat_frame.clone(), content_glass: Default::default(), divider_glass: Default::default(),
        dock_close_lights: Default::default(), project_glass: OverlayGlass::default(), project_picker_open: false, media_glass: OverlayGlass::default(), history_bottom_glass: Default::default(), selected_session_glass: Default::default(), session_card_glass: Default::default(), session_menu_glass: Default::default(), history_preview_glass: Default::default(), deferred_glass: Default::default(), composer_hidden: false, page_animating: false, attachment: attachment.clone(), picker: picker.clone(), sidebar: sidebar_state.clone(), sidebar_glass: Default::default(), topbar: topbar_state.clone(), logical_size: (1280, 800), scale: 1.0, active: true, paused: false,
        closing: false, finished: false, reported_frame: false, startup_probe, started: Instant::now(), clock: MotionClock::default(), preferences, options,
        lights_need_prepaint: false, slider: None, ui_store, ui_store_ready: false, ui_save_error: None, panel_edit_notice: None, drag_snapshot: None,
        pending_reflections: None, reflection_task: None,
    }));
    if !graphics.borrow().ui_store.disabled() {
        let owner = Rc::downgrade(&graphics);
        picker.borrow_mut().bind_places(graphics.borrow().ui_store.file_places().unwrap_or_default(), move |edit| {
            owner.upgrade().ok_or("窗口已关闭")?.borrow_mut().ui_store.edit_file_places(edit)
        });
    }
    let state = graphics.clone();
    let registration = Rc::new(RefCell::new(None)); let app_registration = registration.clone();
    #[cfg(target_os = "linux")]
    let application = gpui_platform::linux(gpui::WindowingModes::WAYLAND);
    #[cfg(not(target_os = "linux"))]
    let application = gpui_platform::application();
    application.with_assets(()).run(move |cx: &mut App| {
        if let Some(start) = startup_probe {
            eprintln!("[oneiron-startup] stage=app_ready pid={} elapsed_ms={:.3}", std::process::id(), ms(start.elapsed()));
        }
        cx.text_system().add_fonts(vec![std::borrow::Cow::Borrowed(pion_native_dev::emoji::FONT)])
            .expect("register embedded Noto Color Emoji");
        gpui_base::init(cx); init_workspace_keys(cx); cx.set_reduce_motion(preferences.reduced_motion);
        if preferences.forced_colors { cx.set_global(pion_native_dev::scroll::ForcedScrollColors); }
        content_glass::install(cx);
        // Use the pre-close decision and one explicit quit after positive receipts.
        // GPUI clears windows before awaiting on_app_quit (200 ms; no quit veto there).
        cx.set_quit_mode(gpui::QuitMode::Explicit);
        let close_state = state.clone();
        let store = Rc::downgrade(&state);
        pion_native_dev::shortcuts::install(shortcuts, move |keys| {
            store.upgrade().unwrap().borrow_mut().ui_store.save_shortcuts(keys)
        });
        let window_state = state.clone();
        let window_options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1280.), px(800.)), cx))),
            window_min_size: Some(size(px(420.), px(240.))),
            app_id: Some(if startup_probe.is_some() { "dev.pion.native.startup-probe" } else { "dev.pion.native" }.into()),
            focus: startup_probe.is_none(),
            ..Default::default()
        };
        let result = cx.open_window(window_options, move |window, cx| {
            if let Some(start) = startup_probe {
                eprintln!("[oneiron-startup] stage=window_builder_enter elapsed_ms={:.3}", ms(start.elapsed()));
                window.set_window_title(&format!("Oneiron startup probe ({})", std::process::id()));
            } else {
                window.set_window_title(if configured_workspace {
                    "Oneiron — 工作区"
                } else {
                    "Oneiron — 诊断预览"
                });
            }
            // WM keeps this surface alive while the shared close entry drains its owners.
            let request_close = Rc::new(move |cx: &mut App| shutdown::request(&close_state, &cx.to_async()));
            let wm_close = request_close.clone();
            window.on_window_should_close(cx, move |_, cx| { wm_close(cx); false });
            graphics_frame::register(window, cx, &window_state, &app_registration, startup_probe);
            cx.set_global(crate::system::file_picker::WindowPicker(picker.clone()));
            let content = cx.new(|cx| MainView::new(window, cx, bounds, attachment, picker, preferences.forced_colors, chat_frame));
            window_state.borrow_mut().history_preview_glass = content.read(cx).history_preview_glass();
            window_state.borrow_mut().deferred_glass.requests = content.read(cx).requests.clone();
            let opening_editor = cx.new(|cx| opening::Editor::new(opening_config, cx));
            let graphics_settings = content.update(cx, |view, cx| {
                view.appearance.opening = Some(opening_editor.clone().into());
                let editor = cx.new(|cx| graphics_settings::GraphicsSettings::new(view.appearance.scroll.clone(), cx));
                view.appearance.graphics = Some(editor.clone().into());
                editor
            });
            let (ui_font, emoji_fonts) = appearance::restore(&content, &window_state, wallpaper_error, window, cx);
            let sidebar = cx.new(|cx| {
                let mut view = SidebarView::new(window, cx, sidebar_state.clone(), preferences.forced_colors);
                if backend.is_some() { view.restore_layout(window_state.borrow().ui_store.sidebar_layout()); }
                view
            });
            let interactions = backend.as_ref().map(|_| cx.new(|cx| {
                let mut panel = InteractionPanel::new(window, cx);
                panel.set_forced_colors(preferences.forced_colors, cx);
                panel
            }));
            let media_dialog = backend.as_ref().map(|_| cx.new(|cx| MediaDialog::<Selection>::new(window, cx, preferences.forced_colors)));
            if let Some(dialog) = &media_dialog { window_state.borrow_mut().media_glass = dialog.read(cx).glass(); }
            let terminal = if let Some(startup) = &backend { startup.terminal(cx) }
                else { cx.new(|cx| crate::terminal_pane::TerminalPane::new(0, false, cx)) };
            let dock = DockHandle::startup(oneiron);
            let backend = backend.zip(interactions.clone()).zip(media_dialog.clone()).map(|((startup, panel), dialog)| {
                content.update(cx, |view, cx| {
                    view.enable_backend_composer(window, cx);
                    view.set_backend_panel(panel.clone(), cx);
                });
                let auth_panel = cx.new(|cx| InteractionPanel::new(window, cx));
                let mut backend = startup.attach(panel, dialog, auth_panel, terminal.clone(), cx);
                backend.mount_workbench(window, cx);
                if let Some(view) = backend.workbench() {
                    let editors = content.read(cx).appearance.clone();
                    view.update(cx, |view, cx| view.set_appearance_extra(editors, cx));
                }
                if preferences.forced_colors && let Some(view) = backend.workbench() {
                    view.update(cx, |view, cx| view.set_palette(crate::theme::NativePalette::Contrast, cx));
                }
                backend.initialize_sidebar(&sidebar, cx);
                dock.use_profile();
                backend.layout_port.bind(dock.clone());
                backend
            });
            let restored_layout = {
                let state = window_state.borrow();
                if dock.profile() { state.ui_store.profile_dock_layout() } else { state.ui_store.dock_layout() }
            };
            if let Some(layout) = restored_layout { dock.restore(layout); }
            let selection = dock.clone();
            let chrome_close = request_close.clone();
            let topbar=cx.new(|cx| TopbarView::new(window,cx,topbar_state.clone(),preferences.forced_colors,dock.clone(),
                Box::new(move |tab,window,cx| {
                    selection.select(tab);
                    // A dock drop can commit directly in Topbar. Root may be
                    // leased during its own tab actions; read it after dispatch.
                    window.defer(cx, |window, cx| {
                        if let Some(root) = RootView::for_window(window, cx) {
                            root.update(cx, |root, cx| root.sync_chat_page(window, cx));
                        }
                    });
                }),
                Box::new(move |owner, window, cx| {
                    let request_close = chrome_close.clone();
                    window.defer(cx, move |window, cx| {
                        if RootView::topbar_window_control_allowed(&owner, window, cx) { request_close(cx); }
                    });
                })));
            topbar.update(cx, |view, cx| view.set_oneiron_navigation(Rc::new(|owner, nav, window, cx| {
                window.defer(cx, move |window, cx| {
                    if let Some(root) = RootView::for_window(window, cx) {
                        root.update(cx, |root, cx| root.navigate_topbar(&owner, nav, window, cx));
                    }
                });
            }), cx));
            if let Some(order) = window_state.borrow().ui_store.topbar_order() {
                topbar.update(cx, |view, cx| view.apply_order(order.keys(), window, cx));
            }
            let root_graphics = window_state.clone();
            let root = cx.new(|cx| {
                appearance::subscribe(&content, &graphics_settings, &opening_editor, window, cx);
                cx.on_focus_lost(window, |this: &mut RootView, window, cx| this.route_unfocused_workspace(window, cx)).detach();
                cx.observe_window_activation(window, |this: &mut RootView, window, cx| {
                    if !window.is_window_active() {
                        this.cancel_opening_drag(cx);
                        this.cancel_keyword(cx);
                        if let Some(backend) = &mut this.backend { backend.retire_resume_drawer(); }
                        this.close_press = None;
                        this.cancel_divider();
                        this.dock.enabled(false);
                        if let Some(backend) = &mut this.backend {
                            backend.set_workbench_input_enabled(false, cx);
                            backend.set_auth_surface(false, cx);
                            backend.retire_inline_references(cx);
                            backend.retire_media_input(false, window, cx);
                            backend.retire_markdown_link_display();
                            backend.retire_slash_mode_display();
                        }
                    }
                    this.graphics.borrow_mut().window_changed(window); cx.notify();
                }).detach();
                cx.observe_window_bounds(window, |this: &mut RootView, window, cx| {
                    this.cancel_opening_drag(cx);
                    this.close_press = None;
                    this.cancel_divider();
                    this.dock.enabled(false);
                    this.graphics.borrow_mut().window_changed(window); cx.notify();
                }).detach();
                let visible_state = root_graphics.clone();
                let visible_dock = dock.clone();
                window.observe_window_visibility(move |_, window, _| {
                    if !window.is_visible() { visible_dock.enabled(false); }
                    visible_state.borrow_mut().window_changed(window); window.refresh();
                }).detach();
                cx.observe_window_visibility(window, |this: &mut RootView, _, window, cx| {
                    if !window.is_visible() { this.sync_terminal_surface(false, window, cx); }
                }).detach();
                if let Some(dialog) = &media_dialog {
                    composer_media::subscribe(dialog, &content, window, cx);
                }
                if let Some(view) = backend.as_ref().and_then(backend_workspace::Workspace::workbench) {
                    subscriptions::workbench(view, &sidebar, window, cx);
                }
                if let Some(panel) = interactions {
                    subscriptions::interactions(&panel, &sidebar, &content, backend.as_ref(), request_close, window, cx);
                    owner_pump::start(backend.as_ref().and_then(backend_workspace::Workspace::attach_history_wake), window, cx);
                }
                let opening = (oneiron && startup_probe.is_none() && opening_config.enabled
                    && !preferences.reduced_motion && !preferences.forced_colors)
                    .then(|| (opening_config, opening::Player::new(opening::Stage::Gather)));
                RootView { terminal, content, sidebar, topbar, dock, graphics_settings, opening_editor, ui_font, emoji_fonts, opening, graphics: root_graphics, panel_focus: cx.focus_handle(),
                    panel_search_focus: None, divider_focus: BTreeMap::new(), divider_grab: None, close_press: None, settings_open: false, global_stats: false,
                    oneiron_recents: Default::default(),
                    page_motion: Default::default(), settings_metadata: None,
                    context_page: None, slash_auth_provider: None, context_scope: None,
                    history_bottom_hover: None, backend,
                    clipboard_read: None,
                    media_dialog, project_modal: None, session_modal: None }
            });
            cx.new(|cx| gpui_base::Root::new(root, window, cx))
        });
        match result {
            Ok(window) => {
                state.borrow_mut().window = Some(window.into());
                if startup_probe.is_none() { cx.activate(true); }
            },
            Err(error) => {
                state.borrow_mut().fail(error.to_string());
                shutdown::request(&state, &cx.to_async());
            }
        }
    });
    drop(registration.borrow_mut().take());
    let state = graphics.borrow();
    if !state.finished { return Err("GPUI event loop ended outside the resource shutdown gate".into()); }
    state.error.clone().map_or(Ok(()), Err)
}

#[cfg(test)]
mod model_focus_tests;

#[cfg(test)]
mod tests;
