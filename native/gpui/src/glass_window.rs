//! GPUI owns the window, input/IME and presentation; raytrace supplies the material.
use std::{cell::{Cell, RefCell}, collections::BTreeMap, future::{Future, poll_fn}, path::PathBuf,
    pin::{Pin, pin}, rc::Rc, sync::Arc, task::Poll, time::{Duration, Instant}};
use gpui::{prelude::*, div, px, size, App, Bounds, Context, Entity, FocusHandle, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    Size, Window, WindowBounds, WindowOptions, WindowingModes};
use gpui_wgpu::{DeviceErrorState, wgpu};
use pion_raytrace_lab::{appearance::SettingsSnapshot, glass_surface::{ChatGlassSurface, GlassSurface}, panel::{Control, PanelEdit},
    preferences::Preferences, renderer::{RenderOptions, Renderer}};
use pion_ui::effects::motion::MotionClock;
#[path = "clipboard_attachment.rs"]
pub(crate) mod clipboard_attachment;
mod frame_clock;
mod graphics_frame;
mod graphics_settings;
mod history_bottom_style;
mod oneiron_home;
mod page_motion;
pub(crate) mod project_picker;
mod replay_layout;
mod reflection_task;
mod root_render;
mod shutdown;
mod startup;

use frame_clock::SvgFrames;
use graphics_frame::{AcceptedUnderlay, LayoutInputs};

use crate::{background_image::DecodedBackground, background_video::{VideoConfig, VideoFrame, VideoSource}, composer_view::{AttachmentControl, ComposerBounds, MainView}, controls::GlassButtonState, system::{file_picker::{LocalFilePicker, Picker}, ui_preferences::Store}};

use crate::{backend_chat::Selection, backend_interactions::{InlineReferenceRequest, InteractionPanel, InteractionRequest, WorkspaceAction, WorkspaceRequest},
    backend_models::{ModelAction, ModelSearch}, backend_workspace, composer_view::BackendPickedFiles, media_dialog::{MediaDialog, MediaDialogRequest}};
use crate::chat_view::{ChatFrameState, OverlayGlass};
use crate::opening;
use crate::controls::{content_glass, slider::SliderInput};
use crate::dot_background::{PreparedBackground, WallpaperSettings, prepare_background};
use crate::sidebar::{NewDraftIntent, SidebarShared, SidebarState, SidebarView};
use crate::business_workbench::{BusinessScope, Destination};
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
    }).chain([TAB_KEYS, "PionGlassTabKeys > Input"].map(|context| {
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
        [crate::backend_interactions::MODEL_KEYS, "PionModelDrawer > Input"].map(|context|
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

fn is_chat_mode_chord(stroke: &gpui::Keystroke) -> bool {
    let mods = stroke.modifiers;
    stroke.key == "tab" && mods.control && !mods.shift && !mods.alt && !mods.platform && !mods.function
}

fn is_chat_mode_press(event: &KeyDownEvent) -> bool {
    !event.is_held && !event.prefer_character_input && is_chat_mode_chord(&event.keystroke)
}

fn keyword_step(stroke: &gpui::Keystroke) -> Option<bool> {
    let mods = stroke.modifiers;
    (stroke.key.eq_ignore_ascii_case("n") && !mods.control && !mods.platform && !mods.alt && !mods.function)
        .then_some(mods.shift || stroke.key == "N")
}

fn init_workspace_keys(cx: &mut App) {
    cx.bind_keys(workspace_tab_bindings());
    // GPUI's no-focus dispatch starts above the workspace. Bridge that
    // case, plus F12 from an outer overlay, only for this window root type.
    cx.intercept_keystrokes(|event, window, cx| {
        let Some(root) = RootView::for_window(window, cx) else { return; };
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
        // This legacy bridge has no repeat bit. Never admit a mode switch here.
        if is_chat_mode_chord(&event.keystroke) { return; }
        // Textarea's vertical movement is bound before raw capture. Consume only
        // an actual history step; otherwise keep the ordinary cursor movement.
        let key = &event.keystroke;
        if matches!(key.key.as_str(), "up" | "down") && !key.modifiers.modified() && !key.modifiers.shift
            && !key.modifiers.function && event.input_preference != gpui::InputPreference::CharacterInput
            && !event.context_stack.iter().any(|c| c.contains("PionSlashActive"))
            && root.update(cx, |root, cx| root.history_bottom_allowed(window, cx)
                && root.content.update(cx, |view, cx| view.recall_input(key.key == "up", window, cx))) {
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
    close_press: Option<(TabId, u64, Point<Pixels>)>,
    settings_open: bool,
    global_stats: bool,
    oneiron_recents: oneiron_home::Recents,
    page_motion: page_motion::PageMotion,
    settings_metadata: Option<pion_native_dev::p7_display::Metadata>,
    context_page: Option<Destination>,
    slash_auth_provider: Option<Option<String>>,
    context_scope: Option<crate::business_wire::BusinessScope>,
    project_modal: Option<project_picker::ProjectModal>,
    history_bottom_hover: Option<((u64, u64), pion_ui::animation::ScalarTransition)>,
    backend: Option<backend_workspace::Workspace>,
    #[cfg(target_os = "linux")]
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
        !self.dock.resizing() && !cx.has_active_drag() && self.project_modal.is_none()
            && !self.sidebar.read(cx).project_dialog_open()
            && !self.media_dialog_open(cx) && !self.workbench_child_open(cx)
            && gpui_base::active_focus_trap(window, cx).is_none()
    }

    pub(super) fn topbar_window_control_allowed(owner: &Entity<TopbarView>, window: &Window, cx: &App) -> bool {
        Self::for_window(window, cx).is_some_and(|root| {
            let root = root.read(cx);
            root.topbar == *owner && root.context_page.is_none() && root.window_control_allowed(window, cx)
        })
    }

    // Sidebar listeners already hold their own entity. Consult only the
    // workspace and editor owners to avoid reentering the calling sidebar.
    pub(super) fn project_action_blocked(owner:&Entity<SidebarView>, window:&mut Window, cx:&mut App, admit:bool) -> bool {
        let Some(root)=Self::for_window(window,cx) else { return true; };
        root.update(cx, |root,cx| root.sidebar!=*owner || root.settings_open || root.context_page.is_some() || root.project_modal.is_some() || root.graphics.borrow().closing
            || root.dock.resizing() || cx.has_active_drag()
            || !window.is_visible() || !window.is_window_active() || gpui_base::active_focus_trap(window,cx).is_some()
            || root.content.update(cx,|view,cx| view.navigation_blocked(window,cx,admit)))
    }

    pub(crate) fn deferred_layer(window: &Window, cx: &App, corner: f32, menu: bool) -> Option<impl IntoElement + use<>> {
        let root = Self::for_window(window, cx)?;
        let graphics = root.read(cx).graphics.borrow();
        graphics.collect_content_glass(window).then(|| graphics.deferred_glass.layer(corner, menu))
    }

    pub(crate) fn selected_session_glass(owner: &Entity<SidebarView>, window: &Window, cx: &App) -> Option<OverlayGlass> {
        let root = Self::for_window(window, cx)?;
        let root = root.read(cx);
        (root.sidebar == *owner).then(|| root.graphics.borrow().selected_session_glass.clone())
    }

    pub(crate) fn session_card_glass(owner: &Entity<SidebarView>, window: &Window, cx: &App)
        -> Option<SessionCards> {
        let root = Self::for_window(window, cx)?;
        let root = root.read(cx);
        (root.sidebar == *owner).then(|| root.graphics.borrow().session_card_glass.clone())
    }

    /// Reads only the adopted catalog and workbench scope. Sidebar input owns
    /// its entity during this call, so do not reenter the sidebar here.
    pub(crate) fn row_task_history(owner: &Entity<SidebarView>, window: &Window, cx: &App, cwd: &str, route: &str) -> Option<RowTaskHistory> {
        let root = Self::for_window(window, cx)?;
        let root = root.read(cx);
        if root.sidebar != *owner || !root.chat_pane_visible(window) || root.context_page.is_some() { return None; }
        root.resolve_row_task_history(cwd, route).map(|(source, _, _)| source)
    }

    fn resolve_row_task_history(&self, cwd: &str, route: &str) -> Option<(RowTaskHistory, Entity<crate::business_workbench::BusinessWorkbench>, String)> {
        let backend = self.backend.as_ref()?;
        let scope = backend.workbench_scope(true);
        if !scope.active { return None; }
        let (view, target, title) = backend.sidebar_task_history(cwd, route)?;
        Some((RowTaskHistory { route: route.to_owned(), target, scope }, view, title))
    }

    fn owns_tab_keys(&self, window: &Window, cx: &App) -> bool {
        if self.context_page.is_some() || self.project_modal.is_some() || self.sidebar.read(cx).project_dialog_open() || self.media_dialog_open(cx)
            || self.workbench_child_open(cx) || gpui_base::active_focus_trap(window, cx).is_some() { return false; }
        // The editor is focused during construction. GPUI's context_stack()
        // indexes the last *rendered* dispatch tree; the first layout has none.
        if !self.graphics.borrow().reported_frame {
            return window.focused(cx).is_none() || self.content.read(cx).owns_text_focus(window, cx);
        }
        if window.focused(cx).is_none() { return true; }
        let contexts = window.context_stack();
        contexts.iter().any(|context| context.contains(WORKSPACE_KEYS))
            && (!contexts.iter().any(|context| context.contains("Input"))
                || self.content.read(cx).owns_text_focus(window, cx))
    }

    fn workspace_tab_scope(&self, window: &Window, cx: &App) -> bool {
        // Workspace cycling belongs to shell/topbar focus. Page controls keep
        // normal traversal; Tab from Settings enters its page controls.
        let bar = self.topbar.read(cx);
        (window.focused(cx).is_none() || self.panel_focus.is_focused(window) || bar.owns_navigation_focus(window))
            && (!self.settings_open || !(bar.settings_button_focused(window)
                || self.panel_focus.is_focused(window) && self.graphics_settings.read(cx).shortcut_open()))
    }

    fn tab_input_blocked(&mut self, window: &mut Window, cx: &mut Context<Self>, admit: bool) -> bool {
        self.graphics.borrow().closing || self.context_page.is_some() || !window.is_visible() || !window.is_window_active()
            || self.project_modal.is_some() || self.sidebar.read(cx).project_dialog_open() || self.media_dialog_open(cx)
            || self.workbench_child_open(cx) || cx.has_active_drag() || gpui_base::active_focus_trap(window, cx).is_some()
            || self.sidebar.update(cx, |v,cx| v.project_composing(window,cx,admit))
            || self.content.update(cx, |v,cx| v.navigation_blocked(window,cx,admit))
    }

    fn topbar_navigation_blocked(&mut self, window: &mut Window, cx: &mut Context<Self>, admit: bool) -> bool {
        self.dock.resizing() || self.sidebar.read(cx).row_menu_open()
            || self.graphics.borrow().sidebar.borrow().request_chat.is_some()
            || self.tab_input_blocked(window, cx, admit)
            || self.terminal.update(cx, |pane, cx| gpui::EntityInputHandler::marked_text_range(pane, window, cx).is_some())
    }

    /// Settings is a body projection. All topbar activations commit through
    /// this one action, after the initiating listener releases the strip.
    fn navigate_topbar(&mut self, owner: &Entity<TopbarView>, nav: OneironNav, window: &mut Window, cx: &mut Context<Self>) {
        if self.topbar != *owner || self.topbar_navigation_blocked(window, cx, false) { return; }
        let oneiron = self.graphics.borrow().oneiron;
        if !oneiron && matches!(nav, OneironNav::Home | OneironNav::Bot) { return; }
        if nav == OneironNav::Settings {
            self.set_settings_page(!self.settings_open, window, cx);
        } else {
            let tab = match nav {
                OneironNav::Home | OneironNav::Bot => TabId::Chat,
                OneironNav::Tab(tab) => tab,
                OneironNav::Settings => unreachable!(),
            };
            if oneiron && matches!(nav, OneironNav::Bot | OneironNav::Tab(TabId::Chat)) {
                let bot = nav == OneironNav::Bot;
                if !self.sidebar.update(cx, |view, cx| view.set_navigation_bot_target(bot, window, cx)) { return; }
            }
            self.set_settings_page(false, window, cx);
            self.dock.set_home(nav == OneironNav::Home);
            self.topbar.update(cx, |view, cx| view.select(tab, window, cx));
            self.sync_chat_page(window, cx);
        }
        self.topbar.update(cx, |view, cx| view.focus_navigation(nav, window, cx));
        cx.notify();
        window.refresh();
    }

    fn set_settings_page(&mut self, settings: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open == settings { return; }
        self.settings_open = settings;
        self.sidebar.update(cx, |view, cx| view.set_settings(settings, window, cx));
        if settings { self.graphics.borrow().sidebar.borrow_mut().section = 0; }
        else {
            self.graphics.borrow_mut().cancel_panel();
            let allowed = self.backend_input_allowed(window, cx);
            restore_f12_search_focus(&self.panel_focus, &mut self.panel_search_focus, window, cx,
                |window, cx| allowed.then(|| self.content.read(cx).model_search_focus(window, cx)).flatten());
            if self.panel_focus.contains_focused(window, cx) && !self.topbar.read(cx).owns_navigation_focus(window) { window.blur(cx); }
        }
        cx.notify();
    }

    fn pane_visible_under_context(&self, tab: TabId, window: &Window) -> bool {
        let graphics = self.graphics.borrow();
        window.is_visible() && !self.settings_open && !graphics.closing && graphics.renderer.is_some() && graphics.error.is_none()
            && self.dock.pane_visible(tab)
    }

    fn chat_pane_visible(&self, window: &Window) -> bool {
        // Context pages still use the underlying Chat selection lease.
        self.pane_visible_under_context(TabId::Chat, window)
    }

    fn dock_page_exposed(&self, tab: TabId, window: &Window) -> bool {
        self.context_page.is_none() && self.pane_visible_under_context(tab, window)
    }

    fn backend_visible(&self, window: &Window, cx: &App) -> bool {
        self.chat_pane_visible(window) && !self.sidebar.read(cx).bot_target()
    }

    fn finish_sidebar_create(&mut self, intent: &crate::sidebar::CreateIntent, window: &mut Window, cx: &mut Context<Self>) {
        use crate::sidebar::{CreateKind, organizer::{OrganizerIntent, OrganizerPage}};
        let Some(backend) = self.backend.as_ref().filter(|b| b.project_cwd() == intent.cwd) else { return; };
        match intent.kind {
            CreateKind::Session => self.sync_chat_page(window, cx),
            CreateKind::Folder => {
                let scope = backend.workbench_scope(true);
                self.open_sidebar_organizer(&OrganizerIntent { page: OrganizerPage::NewFolder, epoch: scope.epoch,
                    cwd: intent.cwd.clone(), path: None, row: None }, window, cx);
            }
            CreateKind::Branch => {
                self.navigate_topbar(&self.topbar.clone(), OneironNav::Tab(TabId::Review), window, cx);
                if !self.dock_page_exposed(TabId::Review, window) || !self.dock_git_allowed(window, cx) { return; }
                self.sync_workbench(window, cx);
                if let Some(view) = self.backend.as_ref().and_then(|b| b.workbench()) {
                    view.read(cx).git().update(cx, |git, cx| git.open_branch_creator(&intent.cwd, cx));
                }
            }
        }
    }

    fn open_new_draft(&mut self, intent: &NewDraftIntent, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open || self.dock.resizing()
            || self.tab_input_blocked(window, cx, false)
            || self.sidebar.read(cx).bot_target()
            || self.sidebar.read(cx).active_session().as_deref() != Some(intent.route.as_str())
            || !self.backend.as_ref().is_some_and(|backend| backend.project_cwd() == intent.cwd.as_str())
        { return; }
        self.topbar.update(cx, |view, cx| view.select(TabId::Chat, window, cx));
        let visible = self.backend_visible(window, cx);
        if let Some(backend) = &mut self.backend && visible {
            // Adopt in the input event turn, before paint or owner polling can
            // reconcile the sidebar with startup/list selection. /new has
            // finished its original-editor cleanup by the time this event runs.
            backend.set_active(true, cx);
            backend.request_sidebar_draft(&intent.route, &self.content, window, cx);
            self.dock.set_home(false);
            self.sync_chat_page(window, cx);
            cx.notify();
        }
    }

    // Keep the selection lease for scoped Settings and visible Git panes;
    // Chat input still follows backend_visible.
    fn backend_owner_visible(&self, window: &Window, cx: &App) -> bool {
        window.is_visible() && !self.graphics.borrow().closing && !self.sidebar.read(cx).bot_target()
            && (self.chat_pane_visible(window) || self.settings_open
                || self.dock_page_exposed(TabId::Status, window) || self.dock_page_exposed(TabId::Tasks, window)
                || self.dock_page_exposed(TabId::Review, window) || self.dock_page_exposed(TabId::GitTree, window))
    }

    fn workbench_overlay_clear(&self, window: &Window, cx: &App) -> bool {
        self.graphics.borrow().sidebar.borrow().request_chat.is_none() && self.selection_overlay_clear(window, cx)
    }

    // Modal, picker, drag and window ownership gate deferred clicks and ACKs.
    fn selection_overlay_clear(&self, window: &Window, cx: &App) -> bool {
        window.is_visible() && window.is_window_active() && !self.dock.resizing() && self.project_modal.is_none()
            && !cx.has_active_drag() && !self.sidebar.read(cx).project_dialog_open() && !self.media_dialog_open(cx)
            && gpui_base::active_focus_trap(window, cx).is_none() && {
                let g = self.graphics.borrow();
                let picker = g.picker.borrow();
                !g.closing && !picker.is_busy() && !picker.closing()
            }
    }

    fn settings_destination(&self) -> Option<Destination> {
        self.settings_open.then(|| self.graphics.borrow().sidebar.borrow().section)
            .and_then(crate::sidebar::section_destination)
    }

    pub(super) fn workbench_input_allowed(&self, window: &Window, cx: &App) -> bool {
        (self.settings_destination().is_some() || self.context_page.is_some() && self.backend_visible(window, cx)
            && self.backend.as_ref().is_some_and(|backend| backend.workbench_scope_matches(self.context_scope.as_ref(), true)))
            && self.workbench_overlay_clear(window, cx)
    }

    fn workbench_child_open(&self, cx: &App) -> bool {
        self.backend.as_ref().and_then(|backend| backend.workbench())
            .is_some_and(|view| view.read(cx).child_surface_open(cx))
    }

    fn dock_git_allowed(&self, window: &Window, cx: &App) -> bool {
        (self.dock_page_exposed(TabId::Review, window) || self.dock_page_exposed(TabId::GitTree, window))
            && !self.sidebar.read(cx).bot_target() && self.workbench_overlay_clear(window, cx)
    }

    fn sync_terminal_surface(&self, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        let exposed = self.dock_page_exposed(TabId::Terminal, window);
        if !exposed && terminal_has_workspace_focus(&self.panel_focus, window, cx) {
            window.blur(cx);
        }
        // Retire input and geometry only; the terminal owner keeps polling
        // the same entity and holds any existing PTY until actual exit.
        let forced = self.graphics.borrow().preferences.forced_colors;
        self.terminal.update(cx, |pane, cx| pane.set_surface(exposed, enabled, forced, cx));
    }

    fn clone_drawer_allowed(&self, window: &Window, cx: &App) -> bool {
        !self.settings_open && self.backend_input_allowed(window, cx) && self.workbench_overlay_clear(window, cx)
            && !self.workbench_child_open(cx)
    }

    fn adopt_settings_metadata(&mut self, metadata: pion_native_dev::p7_display::Metadata, cx: &mut App) {
        if self.graphics.borrow().closing || !metadata.ready || self.settings_metadata.as_ref().is_some_and(|old|
            old.theme_id == metadata.theme_id && old.preferences == metadata.preferences) { return; }
        let forced = self.graphics.borrow().preferences.forced_colors;
        let palette = if forced { crate::theme::NativePalette::Contrast } else {
            metadata.palette().unwrap_or_default()
        };
        if let Some(backend) = &mut self.backend {
            backend.adopt_settings_metadata(&metadata, &self.content, &self.sidebar, cx);
            if let Some(view) = backend.workbench() { view.update(cx, |view, cx| view.set_palette(palette, cx)); }
        }
        self.settings_metadata = Some(metadata);
    }

    fn workbench_presented(&self, window: &Window) -> bool {
        window.is_visible() && !self.graphics.borrow().closing && (self.settings_destination().is_some()
            || self.context_page.is_some() || self.dock.pane_visible(TabId::Tasks)
            || (self.global_stats && self.dock.pane_visible(TabId::Status))
            || self.dock.pane_visible(TabId::Review) || self.dock.pane_visible(TabId::GitTree))
    }

    fn sync_workbench(&mut self, window: &Window, cx: &mut App) {
        if let Some(metadata) = self.backend.as_ref().and_then(|backend| backend.display_metadata()) {
            self.adopt_settings_metadata(metadata, cx);
        }
        if self.context_page.is_some() && self.backend.as_ref().is_none_or(|backend| {
            !backend.workbench_scope_matches(self.context_scope.as_ref(), true)
        }) {
            self.context_page = None;
            self.context_scope = None;
        }
        let clone = self.clone_drawer_allowed(window, cx)
            && self.backend.as_ref().is_some_and(|backend| backend.clone_drawer_current(cx));
        let allowed = clone || self.workbench_input_allowed(window, cx) || self.dock_git_allowed(window, cx);
        let presented = clone || self.workbench_presented(window);
        let destination = self.context_page.or_else(|| self.settings_destination())
            .or(clone.then_some(Destination::Clone));
        let review = self.dock_page_exposed(TabId::Review, window);
        let history = self.dock_page_exposed(TabId::GitTree, window);
        let dock = (review || history).then_some((review, history));
        let tasks = self.dock_page_exposed(TabId::Tasks, window);
        let usage = self.global_stats && self.dock_page_exposed(TabId::Status, window);
        let refresh_git = dock.is_some() && allowed && !self.workbench_child_open(cx);
        if let Some(backend) = &mut self.backend {
            if !clone { backend.retire_clone_drawer(cx); }
            backend.set_workbench_destination(destination, cx);
            backend.sync_workbench_dock(dock, tasks, usage, cx);
            backend.set_workbench_input_enabled(allowed, cx);
            backend.sync_workbench(presented, cx);
            if dock.is_some() && let Some(view) = backend.workbench() {
                view.read(cx).git().update(cx, |pane, cx| pane.refresh_visible(refresh_git, Instant::now(), cx));
            }
        }
    }

    fn set_context_page(&mut self, page: Option<Destination>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if page == self.context_page || !self.workbench_overlay_clear(window, cx) || self.workbench_child_open(cx)
            || (page.is_some() && (self.context_page.is_some() || !self.backend_visible(window, cx)
                || self.backend.as_ref().is_none_or(|b| b.workbench().is_none() || !b.workbench_scope(true).active)
                || self.sidebar.update(cx, |view, cx| view.project_composing(window, cx, true))
                || !self.content.update(cx, |view, cx| view.can_open_settings(window, cx))))
        { return false; }
        self.context_page = page;
        self.context_scope = page.and_then(|_| self.backend.as_ref().map(|b| b.workbench_scope(true)));
        window.focus(&self.panel_focus, cx);
        self.sync_workbench(window, cx);
        if page.is_some() && let Some(view) = self.backend.as_ref().and_then(|backend| backend.workbench()) {
            view.update(cx, |view, cx| view.focus_page(window, cx));
        }
        self.sync_inline_references(false, window, cx);
        let auth_visible = self.auth_surface_visible(window, cx);
        if let Some(backend) = &mut self.backend { backend.set_auth_surface(auth_visible, cx); }
        cx.notify();
        true
    }

    fn open_sidebar_organizer(&mut self, intent: &crate::sidebar::organizer::OrganizerIntent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        use crate::sidebar::organizer::OrganizerPage;
        let Some(view) = self.backend.as_ref().filter(|backend| backend.admits_sidebar_organizer(intent))
            .and_then(|backend| backend.workbench()).cloned() else { return false; };
        if !self.set_context_page(Some(Destination::Organizer), window, cx) { return false; }
        view.update(cx, |view, cx| match (intent.page, intent.path.as_deref(), intent.row.as_ref()) {
            (OrganizerPage::SelectedSession, Some(_), Some(row)) => view.open_row_organizer(row, window, cx),
            (OrganizerPage::Archive, None, None) => view.open_archive(cx),
            (OrganizerPage::NewFolder, None, None) => view.focus_folder_name(window, cx),
            (OrganizerPage::SelectedSession, Some(path), None) => view.select_organizer_session(path, cx),
            _ => {},
        });
        true
    }

    fn session_menu_exposed(&self, window: &Window, cx: &App) -> bool {
        !self.settings_open && self.context_page.is_none() && self.backend_visible(window, cx)
            && self.workbench_overlay_clear(window, cx) && !self.workbench_child_open(cx)
            && !self.sidebar.read(cx).row_menu_open()
    }

    fn start_session_menu(&mut self, intent: &crate::sidebar::organizer::SessionMenuIntent, window: &mut Window, cx: &mut Context<Self>) {
        let background_discard = intent.operation == crate::sidebar::organizer::SessionMenuOperation::DiscardLocalDraft
            && self.backend.as_ref().is_some_and(|backend| backend.is_background_draft_discard(intent));
        let exposed = self.session_menu_exposed(window, cx)
            && (background_discard || (!self.sidebar.update(cx, |view, cx| view.project_composing(window, cx, true))
                && self.content.update(cx, |view, cx| view.can_open_settings(window, cx))));
        if let Some(backend) = &mut self.backend {
            backend.start_session_menu(intent, exposed, &self.content, window, cx);
        }
        self.finish_session_menu(exposed, window, cx);
        cx.notify();
    }

    fn finish_session_menu(&mut self, exposed: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(backend) = &mut self.backend else { return; };
        let pending = backend.session_menu_pending();
        let organizer = backend.take_session_menu_organizer(exposed);
        if pending && !backend.session_menu_pending() { cx.notify(); }
        if let Some(intent) = organizer && !self.open_sidebar_organizer(&intent, window, cx) {
            if let Some(backend) = &mut self.backend { backend.session_menu_not_sent(); }
        }
    }

    fn take_command_pane(&mut self, allowed: bool, window: &mut Window, cx: &mut Context<Self>) {
        use crate::backend_commands::CommandPane;
        let Some(pane) = self.backend.as_mut().and_then(|backend| backend.take_command_pane(allowed, &self.content, window, cx)) else { return; };
        if !allowed || !self.workbench_overlay_clear(window, cx) || self.context_page.is_some() { return; }
        match pane {
            CommandPane::Settings | CommandPane::Usage => {
                let page = if matches!(pane, CommandPane::Settings) { Destination::Capabilities } else { Destination::Usage };
                let sidebar = self.graphics.borrow().sidebar.clone();
                let mut sidebar = sidebar.borrow_mut();
                sidebar.settings_request = Some(true);
                sidebar.settings_section_request = Some(crate::sidebar::destination_section(page));
                window.refresh();
            }
            CommandPane::Fork(path) => {
                if self.set_context_page(Some(Destination::Organizer), window, cx)
                    && let Some(view) = self.backend.as_ref().and_then(|b| b.workbench()) {
                    view.update(cx, |view, cx| view.select_organizer_session(&path, cx));
                }
            }
            CommandPane::Trust => {
                // The existing chat panel owns trust display and approval.
                if let Some(backend) = &mut self.backend { backend.open_slash_trust(); }
            }
            CommandPane::Auth { provider } => {
                self.slash_auth_provider = Some(provider);
                let sidebar = self.graphics.borrow().sidebar.clone();
                let mut sidebar = sidebar.borrow_mut();
                sidebar.settings_request = Some(true);
                sidebar.settings_section_request = Some(crate::sidebar::destination_section(Destination::Providers));
                window.refresh();
            }
        }
        cx.notify();
    }

    fn auth_surface_visible(&self, window: &Window, cx: &App) -> bool {
        self.context_page.is_none() && self.settings_destination() == Some(Destination::Providers)
            && self.workbench_overlay_clear(window, cx)
    }

    fn media_dialog_open(&self, cx: &App) -> bool {
        self.media_dialog.as_ref().is_some_and(|dialog| dialog.read(cx).is_open())
    }

    fn backend_media_visible(&self, window: &Window, cx: &App) -> bool {
        self.context_page.is_none() && self.backend_visible(window, cx)
            && !self.dock.resizing() && !cx.has_active_drag() && !self.sidebar.read(cx).project_dialog_open()
            && self.graphics.borrow().sidebar.borrow().request_chat.is_none()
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

    fn clipboard_surface_visible(&self, window: &Window, cx: &App) -> bool {
        self.backend_media_visible(window, cx) && !self.media_dialog_open(cx)
            && gpui_base::active_focus_trap(window, cx).is_none() && {
                let graphics = self.graphics.borrow();
                let picker = graphics.picker.borrow();
                !graphics.closing && !picker.is_busy() && !picker.closing()
            }
    }

    fn backend_input_allowed(&self, window: &Window, cx: &App) -> bool {
        self.project_modal.is_none() && self.backend_media_visible(window, cx) && window.is_window_active() && !self.media_dialog_open(cx)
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
        let slot = history_bottom_style::slot(offer.clip, composer_top, None);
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

    fn can_dock(&mut self, window: &mut Window, cx: &mut Context<Self>, admit: bool) -> bool {
        !self.settings_open && !self.tab_input_blocked(window,cx,admit)
    }

    pub(super) fn start_divider(&mut self, path: u8, focus: &FocusHandle, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.button != MouseButton::Left || !self.can_dock(window, cx, true)
            || !self.dock.begin_resize(path, event.position) { return; }
        window.focus(focus, cx);
        if !focus.is_focused(window) {
            self.dock.cancel_resize();
            return;
        }
        self.divider_grab = Some(DividerGrab {
            focus: focus.clone(), viewport: window.viewport_size(), scale: window.scale_factor(),
        });
        cx.stop_propagation();
        window.refresh();
    }

    fn cancel_divider(&mut self) -> bool {
        self.divider_grab = None;
        self.dock.cancel_resize()
    }

    fn divider_current(&self, window: &Window) -> bool {
        self.divider_grab.as_ref().is_some_and(|grab| grab.current(window))
    }

    fn divider_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let changed = if event.pressed_button == Some(MouseButton::Left)
            && self.divider_current(window) && self.can_dock(window, cx, false) {
            self.dock.move_resize(event.position)
        } else { self.cancel_divider() };
        if changed { cx.notify(); window.refresh(); }
        cx.stop_propagation();
    }

    fn divider_up(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.button == MouseButton::Left && self.divider_current(window) && self.can_dock(window, cx, false) {
            self.dock.finish_resize(event.position);
            self.divider_grab = None;
        } else { self.cancel_divider(); }
        cx.stop_propagation(); cx.notify(); window.refresh();
    }

    fn divider_exit(&mut self, _: &MouseExitEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_divider();
        cx.stop_propagation(); cx.notify(); window.refresh();
    }
    pub(super) fn step_divider(&mut self, path:u8, event:&KeyDownEvent, window:&mut Window, cx:&mut Context<Self>) {
        let m=event.keystroke.modifiers;
        if !m.modified() && !m.shift && !m.function && !event.prefer_character_input && self.can_dock(window,cx,true)
            && self.dock.step(path,event.keystroke.key.as_str()) { cx.stop_propagation(); cx.notify(); window.refresh(); }
    }
    pub(super) fn press_close_pane(&mut self, tab: TabId, epoch: u64, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let admitted = event.button == MouseButton::Left && self.dock.admits_close(tab, epoch)
            && self.can_dock(window, cx, true);
        self.close_press = admitted.then_some((tab, epoch, event.position));
        if !admitted {
            window.prevent_default();
            cx.stop_propagation();
        }
    }

    pub(super) fn close_pane(&mut self, tab: TabId, epoch: u64, event: &gpui::ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let press = self.close_press.take();
        if !crate::controls::primary_activation(event)
            || matches!(event, gpui::ClickEvent::Mouse(click) if press != Some((tab, epoch, click.down.position)))
            || !self.dock.admits_close(tab, epoch) || !self.can_dock(window, cx, true) {
            return;
        }
        let Some(next) = self.dock.close_pane(tab) else { return; };
        // The pressed button is about to unmount. Move keyboard routing to
        // the workspace without stealing focus from an editor in another pane.
        if !self.content.read(cx).owns_text_focus(window, cx) {
            window.focus(&self.panel_focus, cx);
        }
        if self.topbar.read(cx).selected_tab() != next {
            self.topbar.update(cx, |view, cx| view.select(next, window, cx));
        }
        self.sync_chat_page(window, cx);
        cx.stop_propagation();
        cx.notify();
        window.refresh();
    }

    fn route_unfocused_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Without a focus target GPUI sends raw down/up to its synthetic root,
        // and the global keystroke observer has no repeat bit. Use the existing
        // unstyled workspace handle only in the genuinely vacant, eligible case.
        if window.focused(cx).is_none()
            && self.content.read(cx).workspace_focus_available() && !self.tab_input_blocked(window, cx, false) {
            window.focus(&self.panel_focus, cx);
        }
    }

    fn chat_mode_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !is_chat_mode_press(event) { return; }
        if self.settings_open || self.dock.resizing()
            || self.graphics.borrow().sidebar.borrow().settings_request == Some(true)
            || self.tab_input_blocked(window, cx, true) { return; }
        // Sidebar owns the Settings-flight exclusion and flips the latest chat target.
        if self.sidebar.update(cx, |view, cx| view.toggle_chat_mode(window, cx)) {
            self.dock.set_home(false);
            self.topbar.update(cx, |view, cx| {
                if view.cancel_gesture() { cx.notify(); window.refresh(); }
            });
            cx.stop_propagation();
            cx.notify();
        }
    }

    #[cfg(target_os = "linux")]
    fn composer_paste(&mut self, _: &gpui_base::input::Paste, window: &mut Window, cx: &mut Context<Self>) {
        if !gpui_linux::is_composer_paste_key() || self.backend.is_none()
            || !self.content.read(cx).owns_text_focus(window, cx) { return; }
        // Empty, failed, and repeated pastes must not reach the stock blocking read.
        cx.stop_propagation();
        if self.clipboard_read.is_some() || !self.clipboard_paste_allowed(window, cx)
            || self.content.update(cx, |view, cx| view.clipboard_paste_input_blocked(window, cx)) { return; }
        let Some(editor) = self.content.read(cx).clipboard_text_target(window, cx) else { return; };
        let target = self.content.update(cx, |view, cx| view.clipboard_paste_target(window, cx));
        let Some(read) = gpui_linux::request_composer_paste(target.is_some()) else { return; };
        self.clipboard_read = Some(cx.spawn_in(window, async move |this, cx| {
            let paste = read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.clipboard_read = None;
                let Some(paste) = paste else { return; };
                if !this.clipboard_paste_allowed(window, cx) { return; }
                if let gpui_linux::ComposerPaste::Text(text) = paste {
                    this.content.update(cx, |view, cx| view.apply_clipboard_text(&editor, &text, window, cx));
                } else if let (Some(target), Some(payload)) = (target, clipboard_attachment::media_payload(paste)) {
                    let current = this.content.update(cx, |view, cx| view.clipboard_paste_target(window, cx));
                    if current.as_ref() == Some(&target) && let Some(backend) = &mut this.backend {
                        backend.paste_clipboard(&target, payload, &this.content, window, cx);
                        cx.notify();
                    }
                }
            });
        }));
    }

    #[cfg(target_os = "linux")]
    fn clipboard_paste_allowed(&self, window: &Window, cx: &App) -> bool {
        if !self.sidebar.read(cx).bot_target() {
            return self.backend_input_allowed(window, cx) && self.clipboard_surface_visible(window, cx)
                && !self.workbench_child_open(cx);
        }
        // The configured window still uses the async text paste adapter in
        // Bot mode; the local editor has no backend clipboard/media target.
        if !self.chat_pane_visible(window) || !window.is_window_active() || self.context_page.is_some()
            || self.project_modal.is_some() || self.dock.resizing() || cx.has_active_drag()
            || gpui_base::active_focus_trap(window, cx).is_some() { return false; }
        let graphics = self.graphics.borrow();
        let picker = graphics.picker.borrow();
        !picker.is_busy() && !picker.closing()
    }

    fn cancel_keyword(&mut self, cx: &mut Context<Self>) {
        if self.backend.as_mut().is_some_and(|b| b.cancel_keyword()) {
            self.content.update(cx, |view, cx| view.set_keyword(None, cx));
            cx.notify();
        }
    }

    fn keyword_key(&mut self, key: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let escape = key.key == "escape" && !key.modifiers.modified();
        let step = keyword_step(key);
        if (escape || step.is_some()) && self.history_bottom_allowed(window, cx)
            && !self.content.update(cx, |view, cx| view.backend_draft_has_preedit(window, cx)) {
            if let Some(previous) = step {
                if let Some(backend) = &mut self.backend { backend.step_keyword(previous); }
                cx.notify();
            } else {
                self.cancel_keyword(cx);
            }
            return true;
        }
        self.cancel_keyword(cx);
        false
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified()
            && self.sidebar.update(cx, |view, cx| view.exit_sorting(cx)) {
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if self.sidebar.read(cx).row_menu_open()
            && let Some(consume) = self.sidebar.update(cx, |view, cx| view.row_menu_key(event, window, cx)) {
            if consume {
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        let key = event.keystroke.key.as_str(); let mods = event.keystroke.modifiers;
        let f12 = key == "f12" && !mods.modified() && !mods.shift && !mods.function;
        if self.sidebar.read(cx).project_dialog_open() || self.media_dialog_open(cx) || self.workbench_child_open(cx) {
            if f12 { cx.stop_propagation(); }
            return; // Dialog or child viewer owns its own key path.
        }
        if f12 {
            cx.stop_propagation();
            if event.is_held || self.topbar_navigation_blocked(window, cx, true) { return; }
            let appearance = crate::sidebar::destination_section(Destination::Appearance);
            if self.settings_open && self.graphics.borrow().sidebar.borrow().section == appearance && self.graphics_settings.read(cx).shortcut_open() {
                self.set_settings_page(false, window, cx);
            } else {
                self.panel_search_focus = self.content.read(cx).model_search_focus(window, cx)
                    .filter(|(_, focus)| focus.is_focused(window));
                self.set_settings_page(true, window, cx);
                self.graphics.borrow().sidebar.borrow_mut().section = appearance;
                self.graphics_settings.update(cx, |view, cx| view.reveal(cx));
                window.focus(&self.panel_focus, cx);
            }
            window.refresh();
            return;
        }
        if self.opening_editor.read(cx).dragging() {
            if key == "escape" || key == "tab" { self.cancel_opening_drag(cx); }
            if key != "tab" { cx.stop_propagation(); return; }
        }
        if self.graphics.borrow().slider.is_some() {
            if key == "escape" || key == "tab" {
                self.graphics.borrow_mut().cancel_panel();
                window.refresh();
            }
            if key != "tab" { cx.stop_propagation(); return; }
        }
        if gpui_base::active_focus_trap(window, cx).is_some() { return; }
        if key == "escape" && self.graphics_settings.read(cx).picking() { return; }
        if key == "tab" && !mods.modified() && !mods.shift && !mods.function && self.panel_focus.is_focused(window)
            && self.settings_open && self.graphics_settings.read(cx).shortcut_open() {
            let focus = self.graphics_settings.read(cx).target_focus().clone();
            window.focus(&focus, cx);
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.settings_open && key == "escape" && !mods.modified() && !mods.shift && !mods.function && !event.prefer_character_input {
            if !self.topbar_navigation_blocked(window, cx, !event.is_held) {
                window.prevent_default();
                cx.stop_propagation();
                if !event.is_held { self.set_settings_page(false, window, cx); }
            }
            return;
        }
        if self.context_page.is_some() {
            if key == "escape" && !mods.modified() && !mods.shift && !mods.function && !event.is_held && !event.prefer_character_input
                && self.set_context_page(None, window, cx)
            { cx.stop_propagation(); }
            return;
        }
        if self.dock.resizing() {
            if key=="escape" { self.cancel_divider(); cx.notify(); window.refresh(); }
            cx.stop_propagation(); return;
        }
        if self.content.update(cx, |view, cx| view.model_search_key(event, window, cx)) { return; }
        if matches!(key, "up" | "down" | "enter" | "tab" | "escape")
            && self.content.update(cx, |view, cx| view.slash_key(event, window, cx)) { return; }
        if key == "escape" && !mods.modified() && !mods.shift && !mods.function && !event.prefer_character_input
            && !event.is_held && self.resume_drawer_allowed(window, cx)
            && (self.content.read(cx).owns_text_focus(window, cx)
                || window.context_stack().iter().any(|context| context.contains(crate::backend_interactions::RESUME_KEYS)))
            && self.content.read(cx).command_drawer_current(window, cx)
            && !self.content.update(cx, |view, cx| view.navigation_blocked(window, cx, false))
            && self.backend.as_mut().is_some_and(|backend| backend.cancel_resume_drawer(&self.content, window, cx)) {
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if is_chat_mode_chord(&event.keystroke) {
            self.chat_mode_key(event, window, cx);
            return;
        }
        if self.sidebar.read(cx).project_input_focused(window,cx) { return; }
        if window.focused(cx).is_some() && window.context_stack().iter().any(|c| c.contains(dock_view::DOCK_CONTROL_KEYS)) && key=="tab" {
            if !mods.modified() && !mods.function { if mods.shift { window.focus_prev(cx); } else { window.focus_next(cx); } cx.stop_propagation(); }
            return;
        }
        if mods.alt && mods.shift && !mods.platform && !mods.control && !mods.function && !event.is_held && !event.prefer_character_input {
            let edge=match key { "left"=>Some(Edge::Left), "right"=>Some(Edge::Right), "up"=>Some(Edge::Top), "down"=>Some(Edge::Bottom), _=>None };
            if let Some(edge)=edge && !self.content.read(cx).owns_text_focus(window,cx) && self.can_dock(window,cx,true)
                && self.dock.split_selected(edge) {
                self.sync_chat_page(window, cx);
                cx.stop_propagation(); cx.notify(); window.refresh(); return;
            }
        }
        if event.prefer_character_input || !self.owns_tab_keys(window, cx) { return; }
        let tab = workspace_tab_press(&event.keystroke, window)
            && !self.content.read(cx).owns_text_focus(window, cx)
            && self.workspace_tab_scope(window, cx);
        let digit = mods.control && !mods.shift && !mods.alt && !mods.platform && !mods.function
            && matches!(key.as_bytes(), [b'1'..=b'9']);
        let escape = key == "escape" && !mods.modified() && !mods.shift && !mods.function;
        if !(tab || digit || escape) { return; }
        // Check the live marked range and latched preedit before any
        // shortcut can cancel a press, switch pages, or move focus.
        let blocked = self.topbar_navigation_blocked(window, cx, !event.is_held);
        dispatch_topbar_shortcut(&self.topbar, event, tab, blocked, window, cx);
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
            if !blocked && !self.settings_open {
                view.activate_pane_at(event.position, window, cx);
            }
        });
        if hits_tab && blocked && event.button == MouseButton::Left
            && gpui_base::active_focus_trap(window, cx).is_none() {
            cx.stop_propagation();
        }
    }
}
// Measure the actual flex slot occupied by the media sidebar. Its original
// full-height rail meets the 3003 content-column bar at its right edge.
// The renderer decides contact from the two bounds; nothing is extended here.
fn terminal_has_workspace_focus(workspace: &FocusHandle, window: &Window, cx: &App) -> bool {
    // Focus can already name the editor before GPUI has a rendered dispatch tree.
    // Only a distinct, rendered descendant of the workspace can belong to its terminal pane.
    window.focused(cx).is_some_and(|focus| &focus != workspace && workspace.contains(&focus, window))
        && window.context_stack().iter().any(|context| context.contains(dock_view::TERMINAL_PANE_KEYS))
}

impl RootView {
    fn save_sidebar_layout(&self, layout: &crate::sidebar::SidebarLayout) {
        if let Err(error) = self.graphics.borrow_mut().ui_store.save_sidebar_layout(layout) {
            eprintln!("[oneiron-native] sidebar layout save failed: {error}");
        }
    }

    fn flush_sidebar_folds(&mut self, cx: &mut App) {
        let (layout, patches) = self.sidebar.update(cx, |view, _| view.take_folds());
        if let Some(layout) = layout { self.save_sidebar_layout(&layout); }
        if let Some(backend) = &mut self.backend {
            for patch in patches { backend.save_sidebar_patch(patch); }
        }
    }

    fn sync_chat_page(&self, window: &mut Window, cx: &mut App) {
        // Some("") is an unselected workspace, not a diagnostic preview.
        let backend_route = self.backend.as_ref().map(|backend| backend.chat_route().unwrap_or_default());
        sync_chat_page(&self.content, &self.sidebar, &self.dock, backend_route, window, cx);
    }
}

fn sync_chat_page(content: &Entity<MainView>, sidebar: &Entity<SidebarView>, dock: &DockHandle,
    backend_route: Option<&str>, window: &mut Window, cx: &mut App) {
    let sidebar = sidebar.read(cx);
    // A catalog Select can reserve the next revision while the source route
    // still owns the editor. Only the backend's adopted route may replace it.
    let (bot, route) = match backend_route {
        Some(route) if !sidebar.bot_target() => (false, std::borrow::Cow::Borrowed(route)),
        _ => {
            let (bot, route) = sidebar.preview_chat_route();
            (bot, std::borrow::Cow::Owned(route))
        }
    };
    let (tab, height) = dock.chat_context();
    content.update(cx, |view, cx| {
        view.set_pane_height(height, cx);
        view.set_chat_context(bot, &route, tab, window, cx);
    });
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
    let state = graphics.clone();
    let registration = Rc::new(RefCell::new(None)); let app_registration = registration.clone();
    gpui_platform::linux(WindowingModes::WAYLAND).with_assets(()).run(move |cx: &mut App| {
        if let Some(start) = startup_probe {
            eprintln!("[pion-startup] stage=app_ready pid={} elapsed_ms={:.3}", std::process::id(), ms(start.elapsed()));
        }
        cx.text_system().add_fonts(vec![std::borrow::Cow::Borrowed(pion_native_dev::emoji::FONT)])
            .expect("register embedded Noto Color Emoji");
        gpui_base::init(cx); init_workspace_keys(cx); cx.set_reduce_motion(preferences.reduced_motion);
        // Use the pre-close decision and one explicit quit after positive receipts.
        // GPUI clears windows before awaiting on_app_quit (200 ms; no quit veto there).
        cx.set_quit_mode(gpui::QuitMode::Explicit);
        let close_state = state.clone();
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
                eprintln!("[pion-startup] stage=window_builder_enter elapsed_ms={:.3}", ms(start.elapsed()));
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
            let content = cx.new(|cx| MainView::new(window, cx, bounds, attachment, picker, preferences.forced_colors, chat_frame));
            window_state.borrow_mut().history_preview_glass = content.read(cx).history_preview_glass();
            let opening_editor = cx.new(|cx| opening::Editor::new(opening_config, cx));
            let graphics_settings = content.update(cx, |view, cx| {
                view.appearance.opening = Some(opening_editor.clone().into());
                let editor = cx.new(|cx| graphics_settings::GraphicsSettings::new(view.appearance.scroll.clone(), cx));
                view.appearance.graphics = Some(editor.clone().into());
                editor
            });
            use crate::dot_background::ui::{FontChoice, FontTarget};
            use crate::p4_models::panel_style::CodeFont;
            let font_editor = content.read(cx).wallpaper_editor.clone();
            let rows = window_state.borrow().ui_store.composer_rows();
            content.update(cx, |view, cx| view.set_row_limit(rows, cx));
            font_editor.read(cx).rows.clone().update(cx, |input, cx| input.set_value(rows.to_string(), window, cx));
            let [choice, code, emoji] = [FontTarget::Ui, FontTarget::Code, FontTarget::Emoji]
                .map(|target| window_state.borrow().ui_store.font(target));
            font_editor.update(cx, |editor, cx| {
                editor.set_font(&choice, window, cx);
                editor.set_font(&code, window, cx);
                editor.set_font(&emoji, window, cx);
            });
            cx.set_global(CodeFont(code.primary_family(cx)));
            let ui_font = choice.primary_family(cx);
            let emoji_fonts = gpui_wgpu::emoji_fallbacks(&emoji.resolve(cx)
                .unwrap_or_else(|_| gpui_wgpu::DEFAULT_EMOJI_FAMILY.into()));
            let settings = window_state.borrow().wallpaper_settings.clone();
            let preparation_error = if oneiron && !preferences.forced_colors {
                let (mut source, error) = match prepare_background(&settings, || cx.svg_renderer()) {
                    Ok(source) => (source, None),
                    Err(error) => (PreparedBackground::empty_svg(), Some(error)),
                };
                let mut state = window_state.borrow_mut();
                state.static_wallpaper = !settings.is_dawn_procedural();
                state.svg = source.take_playback().map(SvgFrames::new);
                state.pending_wallpaper = Some(source);
                error
            } else { None };
            content.update(cx, |view, cx| {
                view.set_wallpaper(&settings, window, cx);
                view.set_wallpaper_status(preparation_error.or_else(|| wallpaper_error.clone()), cx);
            });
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
                cx.subscribe_in(&graphics_settings, window, RootView::graphics_action).detach();
                cx.subscribe_in(&opening_editor, window, |this: &mut RootView, editor, config: &opening::Config, window, cx| {
                    if this.settings_destination() != Some(Destination::Appearance) || !this.workbench_overlay_clear(window, cx) { return; }
                    let mut g = this.graphics.borrow_mut();
                    let result = g.ui_store.save_opening(*config);
                    editor.update(cx, |editor, cx| editor.saved(result, !g.ui_store.disabled(), cx));
                }).detach();
                cx.subscribe_in(&font_editor, window, |this: &mut RootView, editor, rows: &crate::dot_background::ui::RowChoice, _, cx| {
                    if !this.settings_open || this.graphics.borrow().closing { return; }
                    let result = this.graphics.borrow_mut().ui_store.save_composer_rows(rows.0);
                    if result.is_ok() { this.content.update(cx, |view, cx| view.set_row_limit(rows.0, cx)); }
                    editor.update(cx, |editor, cx| editor.set_status(result.err(), cx));
                }).detach();
                cx.subscribe_in(&font_editor, window, |this: &mut RootView, editor, choice: &FontChoice, window, cx| {
                    if !this.settings_open || this.graphics.borrow().closing { return; }
                    let result = choice.resolve(cx).and_then(|family| {
                        this.graphics.borrow_mut().ui_store.save_font(choice)?;
                        match choice.1 {
                            FontTarget::Ui => this.ui_font = FontChoice::resolved_primary(family, cx),
                            FontTarget::Code => cx.set_global(CodeFont(FontChoice::resolved_primary(family, cx))),
                            FontTarget::Emoji => this.emoji_fonts = gpui_wgpu::emoji_fallbacks(&family),
                        }
                        window.refresh();
                        Ok(())
                    });
                    editor.update(cx, |editor, cx| {
                        if result.is_ok() { editor.set_font(choice, window, cx); }
                        editor.set_status(result.err(), cx);
                    });
                }).detach();
                cx.subscribe_in(&content, window, |this: &mut RootView, owner, settings: &WallpaperSettings, window, cx| {
                    if owner != &this.content || !this.settings_open || !window.is_window_active()
                        || this.graphics.borrow().closing
                        || crate::sidebar::section_title(this.graphics.borrow().sidebar.borrow().section) != "外观" { return; }
                    let mut settings = settings.clone();
                    let reuse_dawn = {
                        let state = this.graphics.borrow();
                        // Applying an SVG leaves the last applied seed intact, even with a seed draft.
                        if !settings.is_dawn_procedural() { settings.dawn_seed = state.wallpaper_settings.dawn_seed; }
                        !state.preferences.forced_colors && state.oneiron && state.wallpaper_settings.is_dawn_procedural()
                            && settings.is_dawn_procedural()
                    };
                    let result = if reuse_dawn {
                        this.graphics.borrow_mut().apply_wallpaper(&settings, None)
                    } else {
                        prepare_background(&settings, || cx.svg_renderer()).and_then(|source| {
                            this.graphics.borrow_mut().apply_wallpaper(&settings, Some(source))
                        })
                    };
                    let status = Some(match result {
                        Ok(()) if this.graphics.borrow().preferences.forced_colors => "背景已保存，高对比模式下隐藏".to_owned(),
                        Ok(()) => "背景已应用".to_owned(),
                        Err(error) => error,
                    });
                    this.content.update(cx, |view, cx| view.set_wallpaper_status(status, cx));
                    cx.notify();
                    window.refresh();
                }).detach();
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
                    cx.observe(dialog, |_, _, cx| cx.notify()).detach();
                    cx.subscribe_in(dialog, window, |this: &mut RootView, _, event: &MediaDialogRequest<Selection>, window, cx| {
                        let allowed = this.backend_media_visible(window, cx) && window.is_window_active();
                        if let Some(backend) = &mut this.backend { backend.media_action(event, allowed, &this.content, window, cx); cx.notify(); }
                    }).detach();
                    cx.subscribe_in(&content, window, |this: &mut RootView, _, event: &crate::composer_view::MediaClick, window, cx| {
                        if !this.inline_references_allowed(window, cx) { return; }
                        if let Some(backend) = &mut this.backend {
                            backend.inline_media_action(event, &this.content, window, cx);
                            cx.notify();
                        }
                    }).detach();
                    cx.subscribe_in(&content, window, |this: &mut RootView, _, event: &BackendPickedFiles, window, cx| {
                        // A native chooser can return before its window regains activation.
                        if !this.backend_media_visible(window, cx) || this.media_dialog_open(cx)
                            || gpui_base::active_focus_trap(window, cx).is_some()
                            || (event.dropped && !window.is_window_active()) { return; }
                        if let Some(backend) = &mut this.backend { backend.picked_files(event, &this.content, window, cx); cx.notify(); }
                    }).detach();
                }
                if let Some(view) = backend.as_ref().and_then(|backend| backend.workbench()) {
                    cx.subscribe(&sidebar, |this: &mut RootView, _, layout: &crate::sidebar::SidebarLayout, _| {
                        this.save_sidebar_layout(layout);
                    }).detach();
                    cx.subscribe(&sidebar, |this: &mut RootView, _, patch: &crate::sidebar::organizer::SidebarPatch, cx| {
                        if let Some(backend) = &mut this.backend {
                            backend.save_sidebar_patch(patch.clone());
                            cx.notify();
                        }
                    }).detach();
                    cx.subscribe_in(&sidebar, window, |this: &mut RootView, owner, event: &project_picker::OpenProjectPicker, window, cx| {
                        if owner == &this.sidebar { this.open_project_picker(event, window, cx); }
                    }).detach();
                    cx.subscribe_in(&sidebar, window, |this: &mut RootView, sidebar, event: &crate::sidebar::organizer::OrganizerIntent, window, cx| {
                        if *sidebar == this.sidebar { this.open_sidebar_organizer(event, window, cx); }
                    }).detach();
                    cx.subscribe_in(&sidebar, window, |this: &mut RootView, sidebar, event: &crate::sidebar::organizer::SessionMenuIntent, window, cx| {
                        if *sidebar == this.sidebar { this.start_session_menu(event, window, cx); }
                    }).detach();
                    cx.subscribe(view, |this: &mut RootView, view, event: &crate::p4_sessions::OrganizerProjection, cx| {
                        if let Some(backend) = &mut this.backend && backend.workbench() == Some(&view) {
                            backend.project_sidebar_organizer(&this.sidebar, event, cx);
                        }
                    }).detach();
                    cx.subscribe_in(view, window, |this: &mut RootView, view, event: &crate::business_workbench::PreferencesEvent, window, cx| {
                        if this.backend.as_ref().and_then(|backend| backend.workbench()) != Some(&view) { return; }
                        match event {
                            crate::business_workbench::PreferencesEvent::Display { metadata } => {
                                this.adopt_settings_metadata(metadata.clone(), cx);
                            }
                            crate::business_workbench::PreferencesEvent::Navigate { page }
                                if this.workbench_input_allowed(window, cx) => {
                                let destination = match *page {
                                    "notifications" => Destination::Notifications, "usage" => Destination::Usage,
                                    "questions" => Destination::Questions, "subagents" => Destination::Subagents,
                                    _ => return,
                                };
                                this.graphics.borrow().sidebar.borrow_mut().settings_section_request =
                                    Some(crate::sidebar::destination_section(destination));
                            }
                            crate::business_workbench::PreferencesEvent::Command { name, scope }
                                if this.settings_destination() == Some(Destination::Session)
                                    && this.workbench_input_allowed(window, cx) => {
                                if let Some(backend) = &mut this.backend {
                                    backend.settings_command(scope, name, &this.content, window, cx);
                                }
                            }
                            _ => {},
                        }
                        cx.notify();
                        window.refresh();
                    }).detach();
                    cx.observe(view, |_: &mut RootView, _, cx| cx.notify()).detach();
                    // GitTree is a second projection of GitPanel, not its Render impl.
                    let git = view.read(cx).git();
                    cx.observe_in(&git, window, |this: &mut RootView, _, window, cx| {
                        if this.dock_page_exposed(TabId::GitTree, window) { cx.notify(); }
                    }).detach();
                    cx.subscribe_in(view, window, |this: &mut RootView, view, event: &crate::business_wire::BusinessRequest, window, cx| {
                        let tab = if crate::p4_git::history_request(event) { TabId::GitTree } else { TabId::Review };
                        let dock_allowed = this.dock_page_exposed(tab, window) && this.dock_git_allowed(window, cx);
                        let read = crate::business_workbench::settings_read(event)
                            || (event.params["domain"] == "tasks" && event.params["operation"] == "snapshot"
                                && this.dock_page_exposed(TabId::Tasks, window));
                        let allowed = if read { this.workbench_presented(window) }
                            else { (this.workbench_input_allowed(window, cx) || dock_allowed) && !this.workbench_child_open(cx) };
                        if let Some(backend) = &mut this.backend && backend.workbench() == Some(&view) {
                            backend.workbench_request(event, allowed, cx);
                        }
                    }).detach();
                    cx.subscribe_in(view, window, |this: &mut RootView, _, event: &crate::p4_capabilities::ModeChanged, window, cx| {
                        let allowed = this.workbench_input_allowed(window, cx) && !this.workbench_child_open(cx);
                        if let Some(backend) = &mut this.backend { backend.workbench_mode_changed(event, allowed, cx); }
                    }).detach();
                    cx.subscribe(view, |_: &mut RootView, _, _: &crate::p4_tasks::child_session_view::ChildSurfaceEvent, cx| cx.notify()).detach();
                    cx.subscribe_in(view, window, |this: &mut RootView, view, event: &crate::p4_sessions::RewindAction, window, cx| {
                        let exposed = this.workbench_input_allowed(window, cx) && !this.workbench_child_open(cx);
                        if let Some(backend) = &mut this.backend && backend.workbench() == Some(&view) {
                            backend.rewind_action(event, exposed, &this.content, window, cx);
                            cx.notify();
                        }
                    }).detach();
                    use crate::business_workbench::{GitWorktreeSwitch, SessionOpenIntent, SessionOperationReceipt};
                    cx.subscribe_in(view, window, |this: &mut RootView, view, event: &GitWorktreeSwitch, window, cx| {
                        let exposed = this.dock_git_allowed(window, cx) && this.dock_page_exposed(TabId::Review, window);
                        let scope = view.read(cx).scope().clone();
                        let generation = view.read(cx).navigation_revision();
                        let cwd = if exposed && event.confirmed { view.update(cx, |view, cx| view.take_switch(event, cx)) } else { None };
                        if let Some(backend) = &mut this.backend {
                            backend.workbench_git_switch(event, cwd, &scope, generation, exposed, &this.content, window, cx);
                        }
                        cx.notify();
                    }).detach();
                    cx.subscribe_in(view, window, |this: &mut RootView, view, event: &SessionOpenIntent, window, cx| {
                        let exposed = this.workbench_input_allowed(window, cx) && !this.workbench_child_open(cx);
                        if let Some(backend) = &mut this.backend {
                            let before = backend.workbench_selection_revision();
                            backend.open_workbench_archive(event, &view.read(cx).scope().clone(), exposed, &this.content, window, cx);
                            if backend.workbench_selection_revision() != before { this.set_context_page(None, window, cx); }
                        }
                        cx.notify();
                    }).detach();
                    cx.subscribe_in(view, window, |this: &mut RootView, view, event: &SessionOperationReceipt, window, cx| {
                        if !event.is_open_result() { return; }
                        let exposed = this.workbench_input_allowed(window, cx) && !this.workbench_child_open(cx);
                        let scope = view.read(cx).scope().clone();
                        let generation = view.read(cx).navigation_revision();
                        if let Some(backend) = &mut this.backend
                            && !backend.open_workbench_effect(event, &scope, generation, exposed, &this.content, window, cx)
                        {
                            view.update(cx, |view, cx| view.open_not_admitted(event, cx));
                        }
                        cx.notify();
                    }).detach();
                    view.update(cx, |view, cx| view.set_switch_available(true, cx));
                }
                if let Some(panel) = interactions {
                    cx.subscribe_in(&sidebar, window, |this: &mut RootView, owner, intent: &crate::sidebar::CreateIntent, window, cx| {
                        if owner != &this.sidebar || this.topbar_navigation_blocked(window, cx, false) { return; }
                        this.navigate_topbar(&this.topbar.clone(), OneironNav::Tab(TabId::Chat), window, cx);
                        if !this.backend_visible(window, cx) { return; }
                        if let Some(backend) = &mut this.backend {
                            backend.set_active(true, cx);
                            if backend.project_cwd() != intent.cwd {
                                backend.switch_project(intent.cwd.clone(), Some(intent.kind), &this.content, window, cx);
                            } else {
                                this.finish_sidebar_create(intent, window, cx);
                            }
                        }
                    }).detach();
                    cx.subscribe_in(&sidebar, window, |this: &mut RootView, owner, intent: &NewDraftIntent, window, cx| {
                        if owner == &this.sidebar { this.open_new_draft(intent, window, cx); }
                    }).detach();
                    cx.observe_window_visibility(window, |this: &mut RootView, _, window, cx| {
                        if !window.is_visible() && let Some(backend) = &mut this.backend {
                            backend.retire_resume_drawer();
                            backend.retire_media_input(true, window, cx);
                            backend.sync_workbench(false, cx);
                            backend.set_auth_surface(false, cx);
                            backend.retire_inline_references(cx);
                            backend.retire_slash_mode_display();
                        }
                    }).detach();
                    cx.observe_in(&content, window, |this: &mut RootView, _, window, cx| {
                        // IME commits and native paste can edit without a key event.
                        if let Some(backend) = this.backend.as_ref().filter(|b| b.searching())
                            && let Some(route) = backend.chat_route()
                            && this.content.read(cx).backend_draft_receipt(route, cx).is_some_and(|d| !d.text.is_empty()) {
                            this.cancel_keyword(cx);
                        }
                        // Tab commits can hide a page ahead of the next root render.
                        if !this.dock_page_exposed(TabId::Terminal, window) {
                            this.sync_terminal_surface(false, window, cx);
                        }
                        if !this.auth_surface_visible(window, cx) && let Some(backend) = &mut this.backend {
                            if backend.set_auth_surface(false, cx) { cx.notify(); }
                        }
                        this.sync_inline_references(true, window, cx);
                    }).detach();
                    cx.observe_keystrokes(|this: &mut RootView, _, window, cx| {
                        this.sync_inline_references(true, window, cx);
                    }).detach();
                    cx.subscribe_in(&panel, window, |this: &mut RootView, _, event: &InlineReferenceRequest, window, cx| {
                        if !this.inline_references_allowed(window, cx) || this.content.update(cx, |view, cx| view.navigation_blocked(window, cx, true)) { return; }
                        if let Some(backend) = &mut this.backend {
                            backend.inline_reference_action(event, &this.content, window, cx);
                            cx.notify();
                        }
                    }).detach();
                    cx.subscribe_in(&content, window, |this: &mut RootView, owner, event: &crate::chat_view::MarkdownLinkIntent, window, cx| {
                        if owner != &this.content || !this.inline_references_allowed(window, cx)
                            || this.content.update(cx, |view, cx| view.navigation_blocked(window, cx, false)) { return; }
                        if let Some(backend) = &mut this.backend {
                            if event.code().is_some() {
                                if !this.graphics.borrow().closing {
                                    backend.copy_markdown_code(event, &owner, window, cx);
                                }
                            } else {
                                backend.open_markdown_link(event, &owner, window, cx);
                                cx.notify();
                            }
                        }
                    }).detach();
                    cx.subscribe_in(&content, window, |this: &mut RootView, owner, event: &crate::chat_view::SessionControlRequest, window, cx| {
                        if owner != &this.content || !this.history_bottom_allowed(window, cx)
                            || this.graphics.borrow().closing { return; }
                        if event.control == crate::chat_view::SessionControl::Project {
                            this.open_composer_project(event, window, cx);
                        } else if let Some(backend) = &mut this.backend {
                            backend.session_control(event, &owner, window, cx);
                            cx.notify();
                        }
                    }).detach();
                    cx.subscribe_in(&content, window, move |this: &mut RootView, owner, event: &crate::composer_view::BackendComposerEvent, window, cx| {
                        if owner != &this.content || !this.backend_input_allowed(window, cx) { return; }
                        if let crate::composer_view::BackendComposerEvent::Command { route, draft } = event
                            && pion_native_dev::conversation_state::desktop_command_name(&draft.text) == Some("clone")
                        {
                            if this.clone_drawer_allowed(window, cx)
                                && !this.sidebar.update(cx, |view, cx| view.project_composing(window, cx, true))
                            {
                                this.sync_workbench(window, cx);
                                if let Some(backend) = &mut this.backend {
                                    backend.clone_slash(route, draft, &this.content, window, cx);
                                }
                                cx.notify();
                            }
                            return;
                        }
                        if let crate::composer_view::BackendComposerEvent::Command { route, draft } = event
                            && let Some(admitted) = this.backend.as_mut().and_then(|backend| backend.verification_slash(route, draft, &this.content, window, cx))
                        {
                            if admitted && this.set_context_page(Some(Destination::Verification), window, cx) {
                                this.content.update(cx, |view, cx| view.clear_backend_command(route, draft, window, cx));
                            }
                            cx.notify();
                            return;
                        }
                        if let crate::composer_view::BackendComposerEvent::Command { draft, .. } = event
                            && pion_native_dev::conversation_state::desktop_command_name(&draft.text) == Some("resume")
                            && !this.resume_drawer_allowed(window, cx) { return; }
                        if matches!(event, crate::composer_view::BackendComposerEvent::Command { draft, .. }
                            if matches!(pion_native_dev::conversation_state::desktop_command_name(&draft.text), Some("plan" | "yolo")))
                            && !this.inline_references_allowed(window, cx) { return; }
                        let Some(backend) = &mut this.backend else { return; };
                        let close = backend.composer(event, &this.content, &this.sidebar, window, cx);
                        // Show the existing chat and status after an explicit Send;
                        // the backend still owns admission, the draft and any error.
                        if backend.searching() || matches!(event, crate::composer_view::BackendComposerEvent::Send { .. }) {
                            this.dock.set_home(false);
                        }
                        cx.notify();
                        if close.is_some() {
                            let root_id = cx.entity_id();
                            let request_close = request_close.clone();
                            window.defer(cx, move |window, cx| {
                                if RootView::for_window(window, cx).is_some_and(|root| root.entity_id() == root_id) {
                                    request_close(cx);
                                }
                            });
                        }
                    }).detach();
                    cx.subscribe_in(&panel, window, |this: &mut RootView, _, event: &InteractionRequest, window, cx| {
                        let allowed = this.backend_input_allowed(window, cx);
                        if let Some(backend) = &mut this.backend { backend.interaction(event, allowed, cx); }
                    }).detach();
                    cx.subscribe_in(&panel, window, |this: &mut RootView, _, event: &WorkspaceRequest, window, cx| {
                        // The emitter has already admitted the fold and hidden the drawer.
                        // Its display token still goes through Workspace's ownership checks.
                        if matches!(event.action, WorkspaceAction::Model(_, ModelAction::Close)) {
                            if let Some(backend) = &mut this.backend {
                                backend.action(event, &this.content, window, cx);
                                cx.notify();
                            }
                            return;
                        }
                        if event.action.is_queue() && !this.content.read(cx).queue_drawer_current(window, cx) { return; }
                        if !this.backend_input_allowed(window, cx) || this.content.update(cx, |view, cx| view.navigation_blocked(window, cx, true)) { return; }
                        if matches!(event.action, WorkspaceAction::CloneSession(..)) {
                            if this.clone_drawer_allowed(window, cx) && this.content.read(cx).command_drawer_current(window, cx)
                                && !this.sidebar.update(cx, |view, cx| view.project_composing(window, cx, true))
                                && let Some(backend) = &mut this.backend
                            {
                                backend.clone_drawer_action(event, &this.content, window, cx);
                                cx.notify();
                            }
                            return;
                        }
                        if event.action.is_resume() && !this.resume_drawer_allowed(window, cx) { return; }
                        let desktop_choice = event.action.is_desktop_decision();
                        let model_choice = matches!(event.action, WorkspaceAction::Model(..));
                        if (desktop_choice || model_choice) && !this.content.read(cx).command_drawer_current(window, cx) { return; }
                        if desktop_choice && !this.inline_references_allowed(window, cx) { return; }
                        if (model_choice || event.action == WorkspaceAction::OpenModels)
                            && (!this.history_bottom_allowed(window, cx) || this.graphics.borrow().closing) { return; }
                        if let Some(backend) = &mut this.backend {
                            backend.action(event, &this.content, window, cx);
                            cx.notify();
                        }
                    }).detach();
                    if let Some(auth) = backend.as_ref().map(|backend| backend.auth_panel().clone()) {
                        cx.subscribe_in(&auth, window, |this: &mut RootView, _, event: &WorkspaceRequest, window, cx| {
                            let visible = this.auth_surface_visible(window, cx);
                            if let Some(backend) = &mut this.backend {
                                backend.set_auth_surface(visible, cx);
                                if visible && event.action.is_auth() { backend.action(event, &this.content, window, cx); }
                                cx.notify();
                            }
                        }).detach();
                    }
                    let mut history_wake = backend.as_ref().and_then(backend_workspace::Workspace::attach_history_wake);
                    cx.spawn_in(window, async move |this, cx| {
                        let interval = Duration::from_millis(25);
                        let mut timer = cx.background_executor().timer(interval);
                        loop {
                            let timer_due = wait_for_owner_pump(Pin::new(&mut timer), &mut history_wake).await;
                            let keep = this.update_in(cx, |this: &mut RootView, window, cx| {
                                {
                                    let mut graphics = this.graphics.borrow_mut();
                                    if graphics.closing { return false; }
                                    if !graphics.reported_frame { return true; }
                                    if let Some(error) = graphics.observe_startup_error() { graphics.fail(error); }
                                    if graphics.error.is_some() {
                                        drop(graphics);
                                        shutdown::request(&this.graphics, &cx.to_async());
                                        return false;
                                    }
                                }
                                // Share the owner tick even when the sidebar is hidden or idle.
                                if timer_due && this.sidebar.read(cx).folds_due(Instant::now()) {
                                    this.flush_sidebar_folds(cx);
                                }
                                this.sync_project_picker(window, cx);
                                let visible = this.backend_visible(window, cx);
                                let owner_visible = this.backend_owner_visible(window, cx);
                                let (submitted, chat_requested) = {
                                    let graphics = this.graphics.borrow();
                                    let requested = graphics.sidebar.borrow().request_chat.is_some();
                                    (graphics.reported_frame && !graphics.closing, requested)
                                };
                                // Unadmitted sidebar clicks and F12 only pause input.
                                // The adopted page and backend selection own the picker lifetime.
                                let model_visible = visible && this.context_page.is_none();
                                let history_visible = model_visible && !chat_requested;
                                let media_visible = this.backend_media_visible(window, cx);
                                let clipboard_visible = this.clipboard_surface_visible(window, cx) && !this.workbench_child_open(cx);
                                let references_allowed = this.inline_references_allowed(window, cx);
                                let history_input_allowed = history_visible && references_allowed;
                                let catalog_input_allowed = visible && this.context_page.is_none() && this.selection_overlay_clear(window, cx);
                                // Capture the latest actual row click before an older ACK.
                                // Leave the shared intent untouched if render must first expose Chat,
                                // or when the click fails the current input/admission gates.
                                let queued_sidebar = catalog_input_allowed
                                    && this.backend.as_ref().is_some_and(|b| b.sidebar_open_needs_handoff())
                                    && chat_requested && !this.tab_input_blocked(window, cx, false);
                                let bottom_allowed = history_input_allowed && !this.workbench_child_open(cx);
                                let tool_images_visible = bottom_allowed && this.content.read(cx).status_drawer_current(window, cx);
                                let auth_visible = this.auth_surface_visible(window, cx);
                                let menu_exposed = history_input_allowed && this.session_menu_exposed(window, cx)
                                    && (this.backend.as_ref().is_none_or(|backend| !backend.session_menu_pending())
                                        || !this.content.update(cx, |view, cx| view.navigation_blocked(window, cx, false)));
                                let Some(backend) = &mut this.backend else { return false; };
                                if !menu_exposed { backend.retire_session_menu(); }
                                let visibility_changed = backend.set_active(owner_visible, cx);
                                this.sync_workbench(window, cx);
                                let workbench_presented = this.workbench_presented(window) || (this.clone_drawer_allowed(window, cx)
                                    && this.backend.as_ref().is_some_and(|backend| backend.clone_drawer_current(cx)));
                                let Some(backend) = &mut this.backend else { return false; };
                                let mut sidebar_admitted = false;
                                if queued_sidebar {
                                    let sidebar = this.graphics.borrow().sidebar.clone();
                                    let request = sidebar.borrow().request_chat.clone();
                                    if let Some(request) = request {
                                        sidebar_admitted = backend.defer_sidebar_session(request.catalog, request.route.as_deref(), false,
                                            catalog_input_allowed, &this.content, window, cx).unwrap_or(false);
                                        if sidebar_admitted {
                                            sidebar.borrow_mut().request_chat = None;
                                            this.dock.set_home(false);
                                            this.topbar.update(cx, |view, cx| view.select(TabId::Chat, window, cx));
                                        }
                                    }
                                }
                                let auth_changed = backend.set_auth_surface(auth_visible, cx);
                                backend.sync_workbench(workbench_presented, cx);
                                backend.retire_history_bottom(bottom_allowed, &this.content, cx);
                                let (keep, changed) = backend.poll(submitted, history_visible, model_visible, history_input_allowed, catalog_input_allowed, tool_images_visible, media_visible, references_allowed, clipboard_visible, &this.content, window, cx);
                                backend.sync_workbench(workbench_presented, cx);
                                let created = backend.project_picker.created.take();
                                let destination_committed = backend.take_workbench_destination_committed();
                                if destination_committed && this.context_page.is_some() {
                                    this.context_page = None;
                                    this.context_scope = None;
                                    this.sync_workbench(window, cx);
                                    cx.notify();
                                }
                                if let Some(intent) = created { this.finish_sidebar_create(&intent, window, cx); }
                                this.take_command_pane(history_input_allowed, window, cx);
                                let menu_exposed = menu_exposed && this.session_menu_exposed(window, cx);
                                this.finish_session_menu(menu_exposed, window, cx);
                                if changed || visibility_changed || auth_changed || sidebar_admitted {
                                    this.sync_chat_page(window, cx);
                                    cx.notify();
                                }
                                keep
                            });
                            if !matches!(keep, Ok(true)) { break; }
                            if timer_due { timer = cx.background_executor().timer(interval); }
                        }
                    }).detach();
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
                    #[cfg(target_os = "linux")]
                    clipboard_read: None,
                    media_dialog, project_modal: None }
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
/// `true` means the original timer fired and should be rearmed after the pump.
/// Receipt wakes keep that timer alive; an already-due timer retains priority.
async fn wait_for_owner_pump(mut timer: Pin<&mut impl Future<Output = ()>>,
    history_wake: &mut Option<HistoryWakeReceiver>) -> bool {
    if let Some(wake) = history_wake.as_ref() {
        let signal = {
            let mut recv = pin!(wake.recv());
            poll_fn(|cx| {
                if timer.as_mut().poll(cx).is_ready() { return Poll::Ready(None); }
                recv.as_mut().poll(cx).map(Some)
            }).await
        };
        match signal {
            Some(true) => return false,
            Some(false) => { *history_wake = None; timer.await; }
            None => {}
        }
    } else {
        timer.await;
    }
    // The upcoming normal pass also covers any hint already buffered.
    if let Some(wake) = history_wake { let _ = wake.try_recv(); }
    true
}

#[cfg(test)]
mod model_focus_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Render;

    #[test]
    fn history_wake_keeps_timer_priority_and_falls_back_on_disconnect() {
        fn once(timer: impl Future<Output = ()>, wake: &mut Option<HistoryWakeReceiver>) -> Poll<bool> {
            let timer = pin!(timer);
            let wait = wait_for_owner_pump(timer, wake);
            pin!(wait).poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
        }
        let mut owner = pion_native_dev::read_only_owner::ReadOnlyOwner::new_interactive(1);
        let mut wake = Some(owner.attach_history_wake().unwrap());
        let worker = owner.history_wake_notifier().unwrap();
        for _ in 0..1000 {
            worker.notify();
            assert_eq!(once(std::future::pending(), &mut wake), Poll::Ready(false));
        }
        assert_eq!(once(std::future::ready(()), &mut wake), Poll::Ready(true));
        assert_eq!(once(std::future::pending(), &mut wake), Poll::Pending);
        worker.notify();
        assert_eq!(once(std::future::ready(()), &mut wake), Poll::Ready(true));
        assert_eq!(once(std::future::pending(), &mut wake), Poll::Pending);
        worker.notify();
        assert_eq!(once(std::future::pending(), &mut wake), Poll::Ready(false));
        drop(owner);
        worker.notify();
        assert_eq!(once(std::future::pending(), &mut wake), Poll::Pending);
        assert!(wake.is_none());
        assert_eq!(once(std::future::ready(()), &mut wake), Poll::Ready(true));
    }

    #[test]
    fn chat_binding_keeps_the_source_draft_until_the_backend_adopts_a_route() {
        use crate::draft_media::DraftMedia;
        use serde_json::json;

        const A: &str = "session:/fixture/a.jsonl\0a";
        const B: &str = "session:/fixture/b.jsonl\0b";
        const C: &str = "session:/fixture/c.jsonl\0c";
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            let mut entities = None;
            let win = cx.open_window(WindowOptions::default(), |window, cx| {
                let page = cx.new(|cx| {
                    let mut view = MainView::new(window, cx, Default::default(), Default::default(),
                        Picker::default(), false, Default::default());
                    view.enable_backend_composer(window, cx);
                    view
                });
                let rail = cx.new(|cx| {
                    let mut view = SidebarView::new(window, cx, Default::default(), false);
                    view.start_in_sessions();
                    view.set_backend_sessions("/fixture", [A, B, C].into_iter().map(|r| (r.into(), r.into())).collect());
                    view
                });
                entities = Some((page.clone(), rail));
                cx.new(|cx| gpui_base::Root::new(page, window, cx))
            }).unwrap();
            let (page, rail) = entities.unwrap();
            win.update(cx, |_, window, cx| {
                let dock = DockHandle::default();
                sync_chat_page(&page, &rail, &dock, Some(A), window, cx);
                let media = DraftMedia::parse(&json!([{"id":"attachment-0a0529ec-99dd-4049-a3ba-bba56991caa1",
                    "name":"image.png","mimeType":"image/png","width":1,"height":1,"byteLength":16}]), &json!([])).unwrap();
                let source = page.read(cx).backend_draft_entity(A, cx).unwrap();
                let original = page.update(cx, |view, cx| {
                    let empty = view.backend_draft_receipt(A, cx).unwrap();
                    view.restore_backend_draft(A, &empty, "原稿 📝", &media, window, cx).unwrap()
                });
                for highlight in [Some(B), None, Some(C)] {
                    rail.update(cx, |view, _| { view.select_backend_route(highlight); });
                    assert_eq!(rail.read(cx).active_session().as_deref(), highlight);
                    sync_chat_page(&page, &rail, &dock, Some(A), window, cx);
                    assert_eq!(page.read(cx).backend_draft_entity(A, cx), Some(source));
                    assert_eq!(page.read(cx).backend_draft_receipt(A, cx), Some(original.clone()));
                    assert!(page.read(cx).backend_draft_entity(B, cx).is_none());
                    assert!(page.read(cx).backend_draft_entity(C, cx).is_none());
                }
                sync_chat_page(&page, &rail, &dock, Some(C), window, cx);
                assert_ne!(page.read(cx).backend_draft_entity(C, cx).unwrap(), source);
                sync_chat_page(&page, &rail, &dock, Some(A), window, cx);
                assert_eq!(page.read(cx).backend_draft_entity(A, cx), Some(source));
                assert_eq!(page.read(cx).backend_draft_receipt(A, cx), Some(original));
                assert_eq!(page.read(cx).backend_media(A, cx), Some(media));
            }).unwrap();
            cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
        });
    }

    #[test]
    fn hidden_terminal_checks_only_rendered_workspace_descendants() {
        struct FocusTree(FocusHandle, FocusHandle, FocusHandle);
        impl Render for FocusTree {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().track_focus(&self.0)
                    .child(div().track_focus(&self.1))
                    .child(div().key_context(dock_view::TERMINAL_PANE_KEYS).child(div().track_focus(&self.2)))
            }
        }
        gpui_platform::headless().run(|cx| {
            let win = cx.open_window(WindowOptions::default(), |window, cx| cx.new(|cx| {
                let tree = FocusTree(cx.focus_handle(), cx.focus_handle(), cx.focus_handle());
                window.focus(&tree.1, cx);
                assert!(!terminal_has_workspace_focus(&tree.0, window, cx));
                tree
            })).unwrap();
            win.update(cx, |tree, window, cx| {
                for (handle, expected) in [(&tree.0, false), (&tree.1, false), (&tree.2, true)] {
                    window.focus(handle, cx);
                    assert_eq!(terminal_has_workspace_focus(&tree.0, window, cx), expected);
                }
            }).unwrap();
            cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
        });
    }

    #[test]
    fn workspace_tab_keys_outrank_root_and_preserve_textarea_in_the_real_keymap() {
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            let keymap = cx.key_bindings();
            let resolve = |key: &'static str, path: &[&str]| {
                let stroke = gpui::Keystroke::parse(key).unwrap();
                let contexts: Vec<_> = path.iter().map(|name| gpui::KeyContext::parse(name).unwrap()).collect();
                let (bindings, pending) = keymap.borrow().bindings_for_input(&[stroke], &contexts);
                assert!(!pending);
                bindings.into_iter().map(|binding| binding.action().name()).collect::<Vec<_>>()
            };
            let textarea = ["Root", "PionGlassWorkspace PionGlassTabKeys", "Input"];
            let baseline = resolve("tab", &textarea);
            assert!(baseline[0].ends_with("IndentInline"));
            let foreign_input = ["Root", WORKSPACE_KEYS, "Input"];
            let outer_input = ["Root", "Input"];
            let other_ctrl_keys = ["ctrl-shift-tab", "ctrl-alt-tab", "ctrl-1", "ctrl-9"];
            let other_baseline = other_ctrl_keys.map(|key| resolve(key, &textarea));
            assert!(resolve("ctrl-tab", &textarea).is_empty());
            // A focused workspace reserves the chord before raw capture, even
            // against an action bound deeper in its Input context.
            cx.bind_keys([gpui::KeyBinding::new("ctrl-tab", gpui_base::input::IndentInline, Some("Input"))]);
            // A context-free fallback is resolved at the focused depth.
            // Register it early so the scene reservation wins at equal depth.
            cx.bind_keys([
                gpui::KeyBinding::new("tab", gpui_base::input::IndentInline, None),
                gpui::KeyBinding::new("shift-tab", gpui_base::input::OutdentInline, None),
            ]);
            init_workspace_keys(cx);
            assert!(resolve("ctrl-tab", &textarea).is_empty());
            let project_search = ["Root", WORKSPACE_KEYS, "PionProjectSearch", "Input"];
            assert!(resolve("ctrl-tab", &project_search).is_empty());
            assert_eq!(resolve("tab", &project_search), resolve("tab", &foreign_input));
            assert!(!resolve("ctrl-tab", &foreign_input).is_empty());
            assert!(!resolve("ctrl-tab", &outer_input).is_empty());
            assert!(resolve("ctrl-tab", &[]).is_empty());
            assert_eq!(other_ctrl_keys.map(|key| resolve(key, &textarea)), other_baseline);
            let scene = ["Root", "PionGlassWorkspace PionGlassTabKeys"];
            let terminal = ["Root", "PionGlassWorkspace PionGlassTabKeys", "PionTerminal"];
            let terminal_without_shell_focus = ["Root", WORKSPACE_KEYS, "PionTerminal"];
            assert_eq!(resolve("tab", &textarea)[0], baseline[0]);
            assert!(resolve("shift-tab", &textarea)[0].ends_with("OutdentInline"));
            for key in ["tab", "shift-tab"] {
                assert!(resolve(key, &scene).is_empty());
                assert!(resolve(key, &terminal).is_empty());
                assert!(resolve(key, &terminal_without_shell_focus).is_empty());
                assert!(!resolve(key, &foreign_input).is_empty());
                assert!(!resolve(key, &["Root"]).is_empty());
                assert!(!resolve(key, &[]).is_empty()); // No workspace reservation outside its scene.
            }
            for key in ["ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4", "ctrl-5", "ctrl-6", "ctrl-7", "ctrl-8", "ctrl-9", "f12"] {
                assert!(resolve(key, &textarea).is_empty(), "{key} must reach workspace capture");
            }
            assert_eq!(resolve("tab", &["Root", "Input"])[0], baseline[0]);
            assert!(!resolve("shift-enter", &textarea).is_empty());
            let slash = ["Root", "PionGlassWorkspace PionGlassTabKeys", "PionSlashActive", "Input"];
            assert!(resolve("tab", &slash).is_empty(), "completion gets raw Tab before navigation");
            for key in ["up", "down", "enter", "escape"] {
                assert!(!resolve(key, &textarea).is_empty());
                assert!(resolve(key, &slash).is_empty(), "visible slash panel owns {key}");
            }
            assert_eq!(resolve("shift-enter", &slash), resolve("shift-enter", &textarea));
            // calloop resets its stop flag when run starts; quit on its first turn.
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }

    #[test]
    fn keyword_direction_uses_only_plain_n_or_shift_n() {
        for (chord, step) in [("n", Some(false)), ("shift-n", Some(true)), ("ctrl-n", None),
            ("alt-n", None), ("escape", None), ("i", None)] {
            assert_eq!(keyword_step(&gpui::Keystroke::parse(chord).unwrap()), step);
        }
    }

    #[test]
    fn chat_mode_admits_only_a_fresh_exact_binding_press() {
        let mut event = KeyDownEvent {
            keystroke: gpui::Keystroke::parse("ctrl-tab").unwrap(),
            is_held: false,
            prefer_character_input: false,
        };
        assert!(is_chat_mode_press(&event));
        event.is_held = true;
        assert!(!is_chat_mode_press(&event));
        event.is_held = false;
        event.prefer_character_input = true;
        assert!(!is_chat_mode_press(&event));
        event.prefer_character_input = false;
        event.keystroke.modifiers.function = true;
        assert!(!is_chat_mode_press(&event));
        for key in ["tab", "shift-tab", "ctrl-shift-tab", "ctrl-alt-tab", "super-ctrl-tab", "ctrl-1"] {
            event.keystroke = gpui::Keystroke::parse(key).unwrap();
            assert!(!is_chat_mode_press(&event), "{key}");
        }
    }
}
