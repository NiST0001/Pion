//! Ordinary settings pages. Construction is inert; SDK work stays in the existing command owner.
use crate::p4_models::panel_style::{self, PanelPicker};
use crate::{
    agent_wire::Response,
    business_wire::{BusinessPanelState, BusinessRequest, BusinessScope, PanelReadQueue},
    p7_display::Metadata,
    theme::NativePalette,
};
use gpui::{
    Context, Entity, EntityInputHandler, EventEmitter, FocusHandle, Pixels, Role, Subscription,
    Window, div, prelude::*, px,
};
use gpui_base::input::{InputAccessibility, InputEvent, InputState};
use serde_json::{Value, json};
use std::{cell::Cell, rc::Rc};
#[path = "panel_controls.rs"]
mod controls;
#[path = "preferences/data.rs"]
mod data;
#[path = "preferences/views.rs"]
mod views;
use data::{About, Diagnostics, Session};
#[cfg(test)]
#[path = "preferences/interaction_tests.rs"]
mod interaction_tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreferencesPage {
    General,
    Session,
    Appearance,
    About,
    Shortcuts,
    Diagnostics,
}
impl PreferencesPage {
    fn operation(self) -> &'static str {
        match self {
            Self::General | Self::Appearance | Self::Shortcuts => "read",
            Self::Session => "session.read",
            Self::About => "about",
            Self::Diagnostics => "diagnostics.read",
        }
    }
    fn global(self) -> bool {
        matches!(self, Self::General | Self::Appearance | Self::About | Self::Shortcuts)
    }
}
/// The host routes commands through its existing confirmation/permission/fee handling.
#[derive(Clone, Debug)]
pub enum PreferencesEvent {
    Command {
        name: String,
        scope: BusinessScope,
    },
    /// Existing independent settings navigation: notifications, usage, questions, subagents.
    Navigate {
        page: &'static str,
    },
    /// Confirmed metadata; the host applies this to the whole workspace immediately.
    Display {
        metadata: Metadata,
    },
}
fn confirmed_display_write(operation: &str, pending: Option<&BusinessRequest>, original_epoch: u64, epoch: u64) -> bool {
    original_epoch > 0 && original_epoch == epoch
        && matches!(operation, "theme.set" | "display.set")
        && pending.is_some_and(|request| request.params["domain"] == "preferences"
            && request.params["operation"] == operation && request.params["target"].is_null())
}
#[derive(Clone, Copy, PartialEq)]
enum Picker {
    Density,
    NewSessionPosition,
    Steering,
    FollowUp,
}
const NAVIGATION: [(usize, &str, &str, u64, u64); 2] = [
    (1, "historyNavGap", "历史导航条间距（px）", 1, 16),
    (2, "historyNavMaxVisible", "历史导航最大条数", 8, 120),
];

struct Editor {
    input: Entity<InputState>,
    dirty: bool,
    baseline: String,
    _subscription: Subscription,
}

/// Host-owned editors share the Appearance viewport in both workspace modes.
#[derive(Clone)]
pub struct AppearanceExtras {
    pub wallpaper: gpui::AnyView,
    pub opening: Option<gpui::AnyView>,
    pub graphics: Option<gpui::AnyView>,
    pub scroll: gpui::ScrollHandle,
}

const TOOL_START: usize = 3;
const TOOLS: [(&str, &str); 6] = [
    ("jimeng-novel", "即梦 CLI"), ("ffmpeg", "FFmpeg"), ("ffprobe", "FFprobe"),
    ("ffplay", "FFplay"), ("git", "Git"), ("python", "Python"),
];

pub struct PreferencesPanel {
    pub(crate) shortcut_focus: FocusHandle,
    pub(crate) shortcut_error: Option<(&'static str, String)>,
    _shortcut_blur: Subscription,
    page: PreferencesPage,
    palette: NativePalette,
    topbar_inset: Pixels,
    state: BusinessPanelState,
    scope: BusinessScope,
    reads: PanelReadQueue,
    pending: Option<BusinessRequest>,
    navigation_patch: serde_json::Map<String, Value>,
    flight_epoch: u64,
    stamp: Rc<()>,
    selected: bool,
    display: Option<Metadata>,
    session: Option<Session>,
    about: Option<About>,
    diagnostics: Option<Diagnostics>,
    error: Option<&'static str>,
    editors: Vec<Editor>,
    tools: Value,
    tool_results: [String; TOOLS.len()],
    tools_saved: bool,
    picker: PanelPicker<Picker>,
    focus: [FocusHandle; 4],
    emoji_license_open: bool,
    expanded_releases: Vec<String>,
    compact_confirmation: bool,
    migration: Option<String>,
    migration_confirmation: bool,
    appearance_extra: Option<AppearanceExtras>,
    preview_about: Option<(String, String)>,
}
impl EventEmitter<BusinessRequest> for PreferencesPanel {}
impl EventEmitter<PreferencesEvent> for PreferencesPanel {}
impl PreferencesPanel {
    pub fn new(
        tickets: Rc<Cell<u64>>,
        palette: NativePalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let editors = [
            "会话名称",
            "历史导航条间距，1 至 16",
            "历史导航最大条数，8 至 120",
        ]
        .into_iter()
        .chain(TOOLS.iter().map(|&(_, label)| label))
        .enumerate()
        .map(|(index, label)| {
            let input = cx.new(|cx| {
                let mut state = InputState::new(window, cx);
                if index >= TOOL_START { state = state.placeholder("自动查找，或填写程序绝对路径"); }
                state.set_accessibility(
                    InputAccessibility::new(Some(Role::TextInput)).with_label(Some(label.into())),
                );
                state
            });
            let subscription = cx.subscribe_in(&input, window,
                move |panel: &mut Self, input, event: &InputEvent, window, cx| {
                    if !matches!(event, InputEvent::Change) { return; }
                    let value = input.read(cx).value();
                    let editor = &mut panel.editors[index];
                    editor.dirty = value.as_ref() != editor.baseline;
                    if index >= TOOL_START {
                        panel.tool_results[index - TOOL_START].clear();
                        panel.tools_saved = false;
                    }
                    if let Some(&(_, key, _, min, max)) = NAVIGATION.iter().find(|item| item.0 == index) {
                        // A return to the baseline while a different write is in
                        // flight is a new edit. Keep only the last value per field.
                        let writing = panel.pending.as_ref().and_then(|p| p.params["args"]["patch"].get(key));
                        editor.dirty |= writing.is_some();
                        panel.navigation_patch.remove(key);
                        if editor.dirty && panel.preview_about.is_none()
                            && let Some(n) = data::number(value.as_ref(), min, max)
                            && writing != Some(&json!(n))
                            && input.update(cx, |input, cx| input.marked_text_range(window, cx).is_none()) {
                            panel.navigation_patch.insert(key.into(), json!(n));
                            panel.pump(cx);
                        }
                    }
                    cx.notify();
                },
            );
            Editor {
                input,
                dirty: false,
                baseline: String::new(),
                _subscription: subscription,
            }
        })
        .collect();
        let shortcut_focus = cx.focus_handle();
        let blur = cx.on_blur(&shortcut_focus, window, |_, _, cx| {
            crate::shortcuts::cancel(cx.weak_entity());
            cx.notify();
        });
        Self {
            shortcut_focus, shortcut_error: None, _shortcut_blur: blur,
            page: PreferencesPage::General,
            palette,
            topbar_inset: px(0.),
            state: BusinessPanelState::new("preferences", tickets),
            scope: BusinessScope {
                target: None,
                epoch: 0,
                selection: 0,
                active: false,
            },
            reads: PanelReadQueue::new(),
            pending: None,
            navigation_patch: Default::default(),
            flight_epoch: 0,
            stamp: Rc::new(()),
            selected: false,
            display: None,
            session: None,
            about: None,
            diagnostics: None,
            error: None,
            editors,
            tools: Value::Null, tool_results: Default::default(), tools_saved: false,
            picker: PanelPicker::default(),
            focus: std::array::from_fn(|_| cx.focus_handle()),
            emoji_license_open: false,
            expanded_releases: Vec::new(),
            compact_confirmation: false,
            migration: None,
            migration_confirmation: false,
            appearance_extra: None,
            preview_about: None,
        }
    }
    pub fn set_appearance_extra(&mut self, editors: AppearanceExtras, cx: &mut Context<Self>) {
        self.appearance_extra = Some(editors);
        cx.notify();
    }
    /// Static build metadata only. Preview remains inactive and never emits business reads/writes.
    pub fn set_preview_about(&mut self, version: &str, license: &str, cx: &mut Context<Self>) {
        if version.is_empty() || license.is_empty() {
            return;
        }
        self.preview_about = Some((version.to_owned(), license.to_owned()));
        self.reads.retire();
        cx.notify();
    }
    pub fn page(&self) -> PreferencesPage {
        self.page
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) {
        self.palette = palette;
        cx.notify();
    }
    pub fn set_topbar_inset(&mut self, inset: Pixels, cx: &mut Context<Self>) {
        if self.topbar_inset != inset {
            self.topbar_inset = inset;
            cx.notify();
        }
    }
    fn wire_scope(&self) -> BusinessScope {
        if self.page.global() {
            BusinessScope {
                target: None,
                selection: 1,
                ..self.scope.clone()
            }
        } else {
            self.scope.clone()
        }
    }
    pub fn set_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        let changed_target = self.scope.epoch != scope.epoch
            || self.scope.target != scope.target
            || self.scope.selection != scope.selection;
        let epoch_changed = self.scope.epoch != scope.epoch;
        if !scope.active { crate::shortcuts::cancel(cx.weak_entity()); }
        self.scope = scope;
        if changed_target {
            self.session = None;
            self.diagnostics = None;
            self.editors[0].dirty = false;
            self.editors[0].baseline.clear();
            self.compact_confirmation = false;
            self.migration_confirmation = false;
            if epoch_changed {
                self.migration = None;
                self.tools = Value::Null;
                self.tool_results = Default::default();
                self.tools_saved = false;
                self.display = None;
                self.about = None;
                self.navigation_patch.clear();
                for editor in &mut self.editors[1..] { editor.dirty = false; }
            }
            self.stamp = Rc::new(());
            self.picker.retire();
            self.error = None;
        }
        self.state.set_scope(self.wire_scope());
        // A real target/connection change is a new read intent. Pure focus gates retain forms and never retry failures.
        if self.selected && (epoch_changed || (changed_target && !self.page.global())) {
            self.plan_read();
        }
        self.pump(cx);
        cx.notify();
    }
    /// Call for a genuinely selected page, including an explicit click on its current category.
    pub fn set_page(&mut self, page: PreferencesPage, cx: &mut Context<Self>) {
        if self.page != page {
            crate::shortcuts::cancel(cx.weak_entity());
            self.page = page;
            self.stamp = Rc::new(());
            self.picker.retire();
            self.compact_confirmation = false;
            self.migration_confirmation = false;
            // Retire an in-flight page even when both categories use global scope.
            self.state.set_scope(BusinessScope {
                active: false,
                ..self.wire_scope()
            });
            self.state.set_scope(self.wire_scope());
        }
        self.selected = true;
        self.refresh(cx);
    }
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        self.plan_read();
        self.pump(cx);
        cx.notify();
    }
    fn plan_read(&mut self) {
        if self.page == PreferencesPage::Shortcuts || self.preview_about.is_some() {
            self.reads.retire();
            return;
        }
        if self.page == PreferencesPage::Session && self.scope.target.is_none() {
            self.reads.retire();
            self.session = Session::parse(json!({"active":false}));
        } else {
            self.reads.restart([(self.page.operation(), json!({}))]);
        }
    }
    fn pump(&mut self, cx: &mut Context<Self>) {
        if !self.navigation_patch.is_empty() && self.scope.active && self.page.global()
            && self.display.is_some() && !self.state.busy() {
            let patch = Value::Object(std::mem::take(&mut self.navigation_patch));
            self.reads.push_front("display.set", json!({"patch":patch}));
        }
        if let Some(request) = self.reads.next(&mut self.state) {
            self.flight_epoch = self.state.scope().epoch;
            self.pending = Some(request.clone());
            cx.emit(request);
        }
    }
    pub fn can_dispatch(&self, request: &BusinessRequest) -> bool {
        self.state.can_dispatch(request)
    }
    pub fn accepts(&self, response: &Response) -> bool {
        self.pending.as_ref().is_some_and(|p| {
            p.ticket == response.ticket
                && response.connection_epoch == self.flight_epoch
                && p.method == response.method
        })
    }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) -> bool {
        let Some(reply) = self.state.receive(response) else {
            return false;
        };
        let pending = self.pending.take();
        let plan = self.reads.settled();
        let saved_display = !reply.error && confirmed_display_write(&reply.operation, pending.as_ref(), self.flight_epoch, self.scope.epoch);
        if (reply.current || saved_display)
            && (plan
                || matches!(
                    reply.operation.as_str(),
                    "theme.set" | "display.set" | "session.set" | "migration.set" | "tools.set" | "tools.check"
                ))
        {
            if reply.error {
                self.error = Some("操作失败，原有内容和编辑已保留；可重新操作。");
            } else if reply.operation_completed() {
                self.error = None;
            } else if !self.adopt(&reply.operation, reply.payload, pending.as_ref(), cx) {
                self.error = Some("设置响应格式有误，原有内容已保留。");
            } else {
                self.error = None;
            }
        }
        self.pump(cx);
        cx.notify();
        true
    }
    fn adopt(
        &mut self,
        operation: &str,
        payload: Value,
        pending: Option<&BusinessRequest>,
        cx: &mut Context<Self>,
    ) -> bool {
        match operation {
            "tools.check" => {
                let Some(args) = pending.map(|p| &p.params["args"]) else { return false };
                let Some(i) = TOOLS.iter().position(|(key, _)| args["tool"] == *key) else { return false };
                let Some(result) = payload["result"].as_str() else { return false };
                if args["path"] == self.editors[TOOL_START + i].input.read(cx).value().trim() {
                    self.tool_results[i] = result.to_owned();
                }
                true
            }
            "tools.set" => {
                if !payload["paths"].is_object() { return false; }
                self.tools = payload;
                for ((key, _), editor) in TOOLS.iter().zip(&mut self.editors[TOOL_START..]) {
                    editor.baseline = self.tools["paths"][*key].as_str().unwrap_or_default().to_owned();
                    editor.dirty = editor.input.read(cx).value().trim() != editor.baseline;
                }
                self.tools_saved = true;
                true
            }
            "migration.set" => {
                self.migration = payload["migration"].as_str().map(str::to_owned);
                self.migration.is_some()
            }
            "read" | "theme.set" | "display.set" => {
                let Ok(metadata) = Metadata::parse(&payload["display"]) else {
                    return false;
                };
                if operation == "display.set" {
                    if let Some(args) = pending.map(|p| &p.params["args"]["patch"]) {
                        for (index, key, _, _, _) in NAVIGATION {
                            if args.get(key).is_some_and(|v| {
                                v.to_string() == self.editors[index].input.read(cx).value().as_ref()
                            }) {
                                self.editors[index].dirty = false;
                                self.editors[index].baseline = args[key].to_string();
                            }
                        }
                    }
                }
                if operation == "read" {
                    self.tools = payload["tools"].clone();
                    self.migration = payload["migration"].as_str().map(str::to_owned);
                }
                self.display = Some(metadata.clone());
                cx.emit(PreferencesEvent::Display { metadata });
                true
            }
            "session.read" | "session.set" => {
                let Some(session) = Session::parse(payload) else {
                    return false;
                };
                if session.session_name.as_deref()
                    == Some(self.editors[0].input.read(cx).value().as_ref())
                {
                    self.editors[0].dirty = false;
                }
                self.session = Some(session);
                true
            }
            "about" | "about.page" => {
                let Ok(mut about) = serde_json::from_value::<About>(payload) else {
                    return false;
                };
                if operation == "about.page" {
                    let Some(previous) = &self.about else {
                        return false;
                    };
                    if about.offset != previous.release_notes.len()
                        || about.version != previous.version
                        || about.profile_dir != previous.profile_dir
                        || about.agent_dir != previous.agent_dir
                    {
                        return false;
                    }
                    let mut notes = previous.release_notes.clone();
                    notes.append(&mut about.release_notes);
                    about.release_notes = notes;
                } else if about.offset != 0 {
                    return false;
                }
                if let Some(next) = about.next_offset {
                    if next != about.release_notes.len() || next <= about.offset {
                        return false;
                    }
                    self.reads.push_front("about.page", json!({"offset":next}));
                }
                self.about = Some(about);
                true
            }
            "diagnostics.read" => {
                let Ok(diagnostics) = serde_json::from_value(payload) else {
                    return false;
                };
                self.diagnostics = Some(diagnostics);
                true
            }
            _ => false,
        }
    }
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) -> bool {
        if !self.pending.as_ref().is_some_and(|p| p.ticket == ticket) {
            return false;
        }
        let current = self
            .pending
            .as_ref()
            .is_some_and(|p| self.state.can_dispatch(p));
        self.pending = None;
        self.state.rejected(ticket);
        if self.reads.settled() && current {
            self.error = Some("请求未进入传输，编辑已保留。");
        }
        self.pump(cx);
        cx.notify();
        true
    }
    pub fn owner_closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.state.owner_closed(epoch);
        if self.pending.is_some() && self.flight_epoch == epoch {
            self.pending = None;
            self.reads.settled();
        }
        if self.scope.epoch == epoch {
            self.scope.active = false;
            self.state.set_scope(self.wire_scope());
            self.reads.retire();
            self.picker.retire();
        }
        self.pump(cx);
        cx.notify();
    }
    fn enabled(&self) -> bool {
        self.preview_about.is_none() && self.scope.active && !self.state.busy() && self.reads.is_empty()
    }
    fn rename_enabled(&self) -> bool {
        self.preview_about.is_none() && self.scope.active
            && self.scope.target.as_ref().is_some_and(|t| t.session_path.is_some() && t.session_id.is_some())
    }
    fn session_enabled(&self) -> bool {
        self.enabled() && self.session.as_ref().is_some_and(Session::writable)
    }
    fn submit(&mut self, operation: &'static str, args: Value, cx: &mut Context<Self>) {
        if !self.enabled() {
            return;
        }
        self.error = None;
        self.picker.retire();
        self.reads.push_front(operation, args);
        self.pump(cx);
        cx.notify();
    }
    fn session_patch(&mut self, key: &'static str, value: Value, cx: &mut Context<Self>) {
        if !self.session_enabled() {
            return;
        }
        let backend = self
            .session
            .as_ref()
            .and_then(|s| s.backend_id.clone())
            .unwrap();
        self.submit(
            "session.set",
            json!({"expectedBackendId":backend,"patch":{key:value}}),
            cx,
        );
    }
    fn command(&mut self, name: String, cx: &mut Context<Self>) {
        let enabled = if name.starts_with("/name ") { self.rename_enabled() } else { self.session_enabled() };
        if enabled { cx.emit(PreferencesEvent::Command { name, scope: self.scope.clone() }); }
    }
    fn sync_editors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut values = [
            self.session
                .as_ref()
                .and_then(|s| s.session_name.clone())
                .unwrap_or_default(),
            self.display
                .as_ref()
                .and_then(|d| d.preferences.history_nav_gap)
                .unwrap_or(6.)
                .to_string(),
            self.display
                .as_ref()
                .and_then(|d| d.preferences.history_nav_max_visible)
                .unwrap_or(40)
                .to_string(),
        ];
        let preview = self.preview_about.is_some();
        if preview { values.fill(String::new()); }
        let paths = TOOLS.map(|(key, _)| self.tools["paths"][key].as_str().unwrap_or_default().to_owned());
        for (editor, value) in self.editors.iter_mut().zip(values.into_iter().chain(paths)) {
            editor.input.update(cx, |input, cx| input.set_disabled(preview, cx));
            if !editor.dirty
                && (editor.baseline != value || editor.input.read(cx).value().as_ref() != value)
                && !editor.input.update(cx, |input, cx| {
                    input.marked_text_range(window, cx).is_some()
                })
            {
                editor
                    .input
                    .update(cx, |input, cx| input.set_value(value.clone(), window, cx));
                editor.baseline = value;
                editor.dirty = false;
            }
        }
    }
    pub fn settings_composing(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut indices = match self.page {
            PreferencesPage::General => 1..self.editors.len(),
            PreferencesPage::Session => 0..1,
            _ => 0..0,
        };
        indices.any(|index| {
            self.editors[index].input.update(cx, |input, cx| {
                input.marked_text_range(window, cx).is_some()
            })
        })
    }
}
