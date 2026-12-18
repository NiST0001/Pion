//! Composer overlay and UI intents. The host owns backend effects and paints the glass beneath `bounds`.

use std::{cell::{Cell, RefCell}, collections::HashMap, path::PathBuf, rc::Rc, time::Instant};

use gpui::{
    canvas, div, point, prelude::*, px, rgb, AnyElement, App, Bounds, Context, Element,
    ElementId, Entity, EntityInputHandler, ExternalPaths, Focusable, GlobalElementId, InspectorElementId,
    LayoutId, Pixels, Subscription, Window,
};
use pion_native_dev::conversation_state::{DraftReceipt, desktop_command, desktop_command_name};
use pion_ui::{animation::ScalarTransition, effects::motion::MotionClock};
use gpui_base::{Button, Scrollbar, input::{InputEditorStyle, InputEvent, Textarea, TextareaState}};
use crate::{controls::{ButtonGeometry, ControlIcon, GlassButtonState, SmoothScrollHandle, control_icon, paint_icon, primary_activation}, draft_media::DraftMedia, system::file_picker::{Picker, PickerOutcome, PickerPhase}};

mod slash_panel;
pub(crate) use slash_panel::CompletionDetail;
use slash_panel::SlashState;
mod oneiron;
pub(crate) use oneiron::RequestGlass;
mod model_search;
mod sender_button;
mod resize;
mod drafts;
mod backend;
mod status;
mod layout;
mod run_indicator;
pub(crate) use run_indicator::RunStyle;
#[cfg(feature = "creation")]
pub(crate) use run_indicator::caption::render as run_caption;
mod input_history;
pub(crate) use input_history::InputStep;
use crate::inline_trigger::{self, InlineTrigger};
use pion_native_dev::image_reference::{self, ImageReferenceInsertion, ImageReferenceTokens};

pub type AttachmentControl = Rc<RefCell<GlassButtonState>>;

/// The prepainted composer face (3000) and its visible optical inputs, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ComposerMeasurement {
    pub bounds: Bounds<Pixels>,
    /// Visible optical scissor, including pane and viewport; `bounds` defines the full face.
    pub clip: Bounds<Pixels>,
    pub corner_radius: f32,
    /// Normalized focus-light gain, zero for non-Oneiron.
    pub corner_gain: f32,
    pub over_transcript: bool,
}
impl ComposerMeasurement {
    /// Clip the visible area without reshaping the measured optical contour.
    fn clipped(mut self, mask: Bounds<Pixels>, viewport: Bounds<Pixels>) -> Option<Self> {
        self.clip = self.clip.intersect(&self.bounds).intersect(&mask).intersect(&viewport);
        (self.bounds.size.width > px(1.) && self.bounds.size.height > px(1.)
            && self.clip.size.width > px(0.) && self.clip.size.height > px(0.)).then_some(self)
    }
}
pub type ComposerBounds = Rc<RefCell<Option<ComposerMeasurement>>>;

const COMPOSER_SCALE: f32 = 1.5;
const COMPOSER_MIN_HEIGHT: f32 = 68.0 * COMPOSER_SCALE;
const COMPOSER_BOTTOM_MARGIN: f32 = 24.0;
const COMPOSER_ROW_PADDING: f32 = 10.0;
/// The complete single-line, folded composer defines the initial capsule.
#[derive(Clone, Copy)]
pub(crate) struct ComposerShape { pub(crate) radius: f32 }

impl ComposerShape {
    pub(crate) fn new(header: f32) -> Self {
        Self { radius: (COMPOSER_MIN_HEIGHT + header) * 0.5 }
    }

    pub(crate) fn corner(self, width: f32, height: f32) -> f32 {
        self.radius.min(0.5 * width.min(height).max(0.))
    }

    fn max_width(self) -> Pixels {
        // Give the taller initial capsule the same width/height ratio on
        // roomy screens. On narrow screens the surrounding margins win.
        composer_px(1140.) * (2. * self.radius / COMPOSER_MIN_HEIGHT)
    }

    fn measure(self, bounds: Bounds<Pixels>) -> ComposerMeasurement {
        ComposerMeasurement { bounds, clip: bounds, corner_radius: self.corner(bounds.size.width.into(), bounds.size.height.into()),
            corner_gain: 0., over_transcript: false }
    }
}
/// The attachment slot is vertically centered in the initial, single-line composer.
pub(crate) const INITIAL_ATTACHMENT_BOTTOM_INSET: f32 = COMPOSER_BOTTOM_MARGIN + COMPOSER_MIN_HEIGHT * 0.5;

fn composer_px(base: f32) -> Pixels {
    px(base * COMPOSER_SCALE)
}

/// Root owns admission, transport and the outcome of these composer intents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackendComposerEvent {
    Send { route: String, draft: DraftReceipt, queue: bool },
    Command { route: String, draft: DraftReceipt },
    Stop { route: String },
}

/// Paths selected by an explicit user action. Root owns any subsequent preparation.
#[derive(Clone, PartialEq, Eq)]
pub struct BackendPickedFiles {
    pub route: String,
    pub selection: u64,
    pub draft: DraftReceipt,
    pub paths: Vec<PathBuf>,
    pub dropped: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BackendComposerAdmission {
    #[default]
    Unavailable,
    Waiting,
    Ready,
    Stop,
    /// The explicit button stops; Enter still submits through Bridge.send.
    StopAndSend,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SenderAction {
    Send,
    Command(u64), // Draft revision witnessed by the rendered button.
    Stop,
}

#[derive(PartialEq, Eq, Hash)]
enum EditorKey {
    Preview(Option<u64>),
    Bot(String),
    Backend(Option<String>),
}

fn next_revision(clock: &Cell<u64>) -> u64 {
    let next = clock.get().checked_add(1).expect("composer draft revision exhausted");
    clock.set(next);
    next
}

fn backend_sendable(text: &str, has_media: bool) -> bool {
    (!text.trim().is_empty() || has_media) && !desktop_command(text)
}

fn classify_sender(admission: BackendComposerAdmission, command_admitted: bool, revision: u64, text: &str, has_media: bool) -> Option<SenderAction> {
    match admission {
        BackendComposerAdmission::Stop | BackendComposerAdmission::StopAndSend => Some(SenderAction::Stop),
        _ if desktop_command_name(text) == Some("quit") => Some(SenderAction::Command(revision)),
        _ if command_admitted && desktop_command(text) => Some(SenderAction::Command(revision)),
        BackendComposerAdmission::Ready if backend_sendable(text, has_media) => Some(SenderAction::Send),
        _ => None,
    }
}

fn classify_editor_submit(admission: BackendComposerAdmission, command_admitted: bool, revision: u64, text: &str, has_media: bool) -> Option<SenderAction> {
    // The button and Enter have independent intents during an active turn.
    // Stop-only covers an unresolved Send/abort and keeps that lane exclusive.
    let admission = match admission {
        BackendComposerAdmission::StopAndSend => BackendComposerAdmission::Ready,
        BackendComposerAdmission::Stop => return None,
        admission => admission,
    };
    classify_sender(admission, command_admitted, revision, text, has_media)
}

mod media_strip;
pub(crate) use media_strip::MediaClick;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ClipboardEditor {
    entity: gpui::EntityId,
    revision: u64,
    selection: std::ops::Range<usize>,
    cursor: usize,
}

/// Exact editor and draft witnessed by the focused Paste action. Re-capture
/// before applying a prepared batch; focus and marked text are checked live.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct BackendPasteTarget {
    pub route: String,
    pub selection: u64,
    pub draft: DraftReceipt,
    pub editor: ClipboardEditor,
    focus_revision: u64,
}

struct EditorSlot {
    input: Entity<TextareaState>,
    media: DraftMedia,
    revision: Rc<Cell<u64>>,
    inline_changes: Rc<Cell<usize>>,
    image_tokens: Rc<RefCell<ImageReferenceTokens>>,
    recalled: Option<input_history::Recall>,
    retired_media: DraftMedia,
    clipboard_revision: u64,
    paste_focus_revision: u64,
    clipboard_selection: (std::ops::Range<usize>, usize),
    scroll: SmoothScrollHandle,
    saw_preedit: bool,
    // Actual backend draft transaction, distinct from the disabled state of a parked editor.
    frozen: bool,
    _composition: Subscription,
    _events: Subscription,
}

impl EditorSlot {
    fn has_preedit(&self, window: &mut Window, cx: &mut App) -> bool {
        // Query this entity directly: it may be parked or unfocused, and the
        // pointer-admission latch can outlive the actual marked range.
        self.input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
    }

    fn receipt(&self, cx: &App) -> DraftReceipt {
        DraftReceipt {
            revision: self.revision.get(), text: self.input.read(cx).value().to_string(),
            attachment_ids: self.media.attachment_ids(), reference_ids: self.media.reference_ids(),
        }
    }

    fn apply_reference_edit(&mut self, text: &str, plan: &ImageReferenceInsertion, image: Option<&str>,
        window: &mut Window, cx: &mut App,
    ) -> bool {
        let mut tokens = self.image_tokens.borrow().clone();
        let Some(next) = tokens.edit(text, plan, image) else { return false; };
        if !self.media.clone().append(DraftMedia::default(), &next) { return false; }
        self.input.update(cx, |input, cx| input.replace_text_in_range(Some(plan.range.clone()), &plan.text, window, cx));
        self.inline_changes.set(self.inline_changes.get() + 1);
        if &*self.input.read(cx).value() != next.as_str() {
            self.image_tokens.borrow_mut().clear();
            return false;
        }
        *self.image_tokens.borrow_mut() = tokens;
        true
    }

    fn remap_image_tokens(&mut self, text: &str, ids: &[String], media: &DraftMedia, window: &mut Window, cx: &mut App) -> bool {
        let mut tokens = self.image_tokens.borrow().clone();
        let mut selection = self.input.read(cx).selected_range(); // Base byte offsets.
        if let Some(next) = tokens.remap(text, ids, &mut selection) {
            if !media.clone().append(DraftMedia::default(), &next) { return false; }
            self.input.update(cx, |input, cx| {
                // Silent, atomic text/media update; no separate draft receipt or focus change.
                input.set_value(next, window, cx);
                input.set_selected_range(selection, cx);
            });
            self.scroll.cancel();
        }
        *self.image_tokens.borrow_mut() = tokens;
        true
    }

    fn replace_draft(&mut self, text: &str, media: &DraftMedia, clock: &Cell<u64>, window: &mut Window, cx: &mut App) -> bool {
        if self.has_preedit(window, cx) { return false; }
        self.set_unmarked_draft(text, media, clock, window, cx);
        true
    }

    fn set_unmarked_draft(&mut self, text: &str, media: &DraftMedia, clock: &Cell<u64>, window: &mut Window, cx: &mut App) {
        self.input.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        self.media = media.clone();
        self.end_recall();
        self.image_tokens.borrow_mut().clear();
        // Base's set_value emits no Change; advance the revision for the whole draft.
        self.revision.set(next_revision(clock));
        self.scroll.cancel();
    }
}

pub struct ComposerView {
    #[cfg(test)]
    headless_sender: bool,
    editor: EditorSlot,
    editor_key: EditorKey,
    parked: HashMap<EditorKey, EditorSlot>,
    revision_clock: Rc<Cell<u64>>,
    selected_backend_route: Option<String>,
    backend: Option<BackendComposerAdmission>,
    backend_command_admitted: bool,
    sender_scope: u64,
    sender_press: Option<(u64, SenderAction, gpui::Point<Pixels>)>,
    editor_scroll_motion: bool,
    attachment: AttachmentControl,
    picker: Picker,
    // Capture the route at the actual chooser start, never on asynchronous completion.
    route: Option<(bool, String)>,
    picker_route: Option<((bool, String), u64)>,
    backend_media_selection: Option<u64>,
    // A disarm/rearm or a blocked transition retires in-flight UI intent, even with the same selection revision.
    backend_media_epoch: u64,
    attachment_press: Option<gpui::Point<Pixels>>,
    slash: SlashState,
    model_search: Option<model_search::SearchEditor>,
    forced_colors: bool,
    blocked: bool,
    oneiron: bool,
    oneiron_home: bool,
    sender_hover: sender_button::Hover,
    sender_scratch: Option<ChatFrameState>,
    sender_published: Option<ChatFrameState>,
    oneiron_clock: Instant,
}

/// Display metadata only. Ordinary session history follows the chooser's captured route.
struct SessionPickerEvent { route: String, status: PickerStatus }
impl gpui::EventEmitter<SessionPickerEvent> for ComposerView {}
impl gpui::EventEmitter<BackendComposerEvent> for ComposerView {}

struct BackendFileSelection { picker_id: Option<u64>, epoch: u64, picked: BackendPickedFiles }
impl gpui::EventEmitter<BackendFileSelection> for ComposerView {}

impl ComposerView {
    /// Call `gpui_base::init` once before constructing the view.
    fn new(window: &mut Window, cx: &mut Context<Self>, attachment: AttachmentControl, picker: Picker, forced_colors: bool) -> Self {
        let revision_clock = Rc::new(Cell::new(0));
        let editor = Self::new_editor(window, cx, forced_colors, 20, revision_clock.clone());
        Self { #[cfg(test)] headless_sender: false, editor, editor_key: EditorKey::Preview(None), parked: HashMap::new(), revision_clock,
            selected_backend_route: None, backend: None, backend_command_admitted: false, sender_scope: 0, sender_press: None,
            editor_scroll_motion: false, attachment, picker,
            route: Some((false, String::new())), picker_route: None, backend_media_selection: None,
            backend_media_epoch: 0, attachment_press: None, slash: SlashState::default(), model_search: None, forced_colors, blocked: false,
            oneiron: false, oneiron_home: false, sender_hover: Default::default(),
            sender_scratch: None, sender_published: None, oneiron_clock: Instant::now() }
    }

    fn new_editor(window: &mut Window, cx: &mut Context<Self>, forced_colors: bool, rows: usize, clock: Rc<Cell<u64>>) -> EditorSlot {
        let scroll = SmoothScrollHandle::editor();
        let measure_scroll = scroll.clone();
        let input = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx)
                .placeholder("写点什么")
                .auto_grow(1, rows)
                .submit_on_enter(true);
            let foreground = if forced_colors { rgb(0xffffff) } else { rgb(0xe8f4f5) }.into();
            state.set_editor_style(InputEditorStyle {
                foreground,
                muted_foreground: if forced_colors { rgb(0xffffff) } else { rgb(0xa9babc) }.into(),
                selection: if forced_colors { rgb(0x005fcc) } else { rgb(0x496d80) }.into(),
                caret: foreground,
                ..Default::default()
            });
            // Retain Base's axis, theme defaults and immediate offset writes
            // on the same editor handle. The unpadded Textarea uses the same
            // track and scroll viewport size; no layout gutter is introduced.
            state.set_scrollbar_renderer(Some(Rc::new(move |context, window, _| {
                let scrollbar = Scrollbar::new(&context).axis(context.axis());
                measure_scroll.measure_editor(context, window);
                scrollbar.into_any_element()
            })));
            state
        });
        // Track the current composition on the original editor entity.
        let composition = cx.observe_in(&input, window, |this, input, window, cx| {
            if input != this.editor.input { return; }
            let marked = input.update(cx, |state, cx| state.marked_text_range(window, cx).is_some());
            let state = input.read(cx);
            let selection = (state.selected_range(), state.cursor());
            if marked || selection != this.editor.clipboard_selection {
                this.editor.clipboard_revision = this.editor.clipboard_revision.saturating_add(1);
                this.editor.clipboard_selection = selection;
            }
            if marked { this.editor.image_tokens.borrow_mut().clear(); }
            this.editor.saw_preedit = marked;
            this.update_scroll_gate(window, cx, marked);
            this.sync_slash(false, window, cx);
        });
        let revision = Rc::new(Cell::new(next_revision(&clock)));
        let changed_revision = revision.clone();
        let inline_changes = Rc::new(Cell::new(0usize));
        let recorded_changes = inline_changes.clone();
        let image_tokens = Rc::new(RefCell::new(ImageReferenceTokens::default()));
        let live_tokens = image_tokens.clone();
        let events = cx.subscribe_in(&input, window, move |this, input, event: &InputEvent, window, cx| {
            // Track edits even if this slot was parked before GPUI delivered Change.
            if matches!(event, InputEvent::Change) {
                if let Some(remaining) = recorded_changes.get().checked_sub(1) {
                    recorded_changes.set(remaining);
                } else {
                    live_tokens.borrow_mut().clear();
                    changed_revision.set(next_revision(&clock));
                }
            }
            if *input != this.editor.input { return; }
            if matches!(event, InputEvent::Change | InputEvent::Blur) { this.editor.scroll.cancel(); }
            if matches!(event, InputEvent::Focus | InputEvent::Blur) {
                let marked = input.update(cx, |state, cx| state.marked_text_range(window, cx).is_some());
                this.update_scroll_gate(window, cx, marked);
                if this.oneiron && !this.forced_colors {
                    // Re-run the host's focus sample, including when the Textarea
                    // changed focus without a workspace-level pointer/key action.
                    window.refresh();
                }
            }
            if matches!(event, InputEvent::Blur) {
                this.editor.paste_focus_revision = this.editor.paste_focus_revision.saturating_add(1);
                if this.slash.dismiss() { cx.notify(); }
            }
            if matches!(event, InputEvent::Change) {
                this.editor.end_recall();
                this.sync_slash(true, window, cx);
                if this.backend.is_some() { cx.notify(); }
            }
            if this.blocked || this.editor_backend().is_some() { return; }
            if let InputEvent::PressEnter { shift: false, secondary: false } = event {
                // Keep the preview's existing IME and submit behavior.
                let composing = input.update(cx, |state, cx| state.marked_text_range(window, cx).is_some());
                if !composing { eprintln!("[oneiron-native] send disabled; local draft retained"); }
            }
        });
        EditorSlot { input, recalled: None, media: DraftMedia::default(), retired_media: DraftMedia::default(),
            revision, inline_changes, image_tokens, scroll, saw_preedit: false,
            frozen: false, clipboard_revision: 0, paste_focus_revision: 0, clipboard_selection: (0..0, 0),
            _composition: composition, _events: events }
    }

    /// Move the actual Base state (including selection, undo and scroll),
    /// without copying text through `set_value` or sharing IME admission.
    fn select_editor(&mut self, key: EditorKey, rows: usize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.editor_key == key { return false; }
        // A host selection may publish after the search started composing.
        // Its mounted input can finish normally while the draft slots change.
        let search_focused = !self.defer_model_search_exit(window, cx) && self.finish_model_search(false, window, cx);
        self.editor.scroll.set_animation_enabled(false);
        self.editor.scroll.cancel();
        let had_focus = self.editor.input.update(cx, |input, cx| {
            let focus = input.focus_handle(cx).tab_stop(false);
            let had_focus = focus.is_focused(window);
            if had_focus { window.blur(cx); }
            input.set_disabled(true, cx);
            had_focus
        });
        let next = self.parked.remove(&key)
            .unwrap_or_else(|| Self::new_editor(window, cx, self.forced_colors, rows, self.revision_clock.clone()));
        let previous = std::mem::replace(&mut self.editor, next);
        self.parked.insert(std::mem::replace(&mut self.editor_key, key), previous);
        let disabled = self.blocked || self.editor_frozen();
        let tab_stop = !self.blocked && self.model_search.is_none();
        let style = oneiron::editor_style(self.oneiron, self.forced_colors);
        self.editor.input.update(cx, |input, cx| {
            input.set_editor_style(style);
            input.set_auto_grow(1, rows, cx);
            input.focus_handle(cx).tab_stop(tab_stop);
            input.set_disabled(disabled, cx);
        });
        cx.notify();
        had_focus || search_focused
    }

    fn update_scroll_gate(&self, window: &Window, cx: &App, marked: bool) {
        let picker = self.picker.borrow();
        self.editor.scroll.set_animation_enabled(self.editor_scroll_motion && !self.blocked && !marked
            && !picker.is_busy() && !picker.closing() && self.editor.input.read(cx).focus_handle(cx).is_focused(window));
    }

    fn composition_blocks(&mut self, _admit: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let marked = self.editor.has_preedit(window, cx);
        self.editor.saw_preedit = marked;
        marked
    }

    fn editor_backend(&self) -> Option<BackendComposerAdmission> {
        if matches!(self.editor_key, EditorKey::Backend(_)) { self.backend } else { None }
    }

    fn editor_frozen(&self) -> bool {
        self.editor.frozen
    }

    fn active_backend_route(&self) -> Option<&str> {
        self.backend?;
        let EditorKey::Backend(Some(route)) = &self.editor_key else { return None; };
        match &self.route {
            Some((false, visible)) if visible == route && !route.is_empty() => Some(route.as_str()),
            _ => None,
        }
    }

    fn backend_media_scope(&self) -> Option<(&str, u64)> {
        if self.model_search.is_some() { return None; }
        Some((self.active_backend_route()?, self.backend_media_selection?))
    }

    fn capture_inline_trigger(&self, route: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<(DraftReceipt, InlineTrigger)> {
        if self.blocked || self.editor_frozen() || self.backend_media_scope().map(|(active, _)| active) != Some(route)
            || !window.is_visible() || !window.is_window_active() || cx.has_active_drag()
            || gpui_base::active_focus_trap(window, cx).is_some() { return None; }
        {
            let picker = self.picker.borrow();
            if picker.is_busy() || picker.closing() { return None; }
        }
        let selection = self.editor.input.update(cx, |input, cx| {
            if !input.is_editable() || !input.focus_handle(cx).is_focused(window)
                || input.marked_text_range(window, cx).is_some() { return None; }
            input.selected_text_range(false, window, cx).map(|s| s.range)
        })?;
        let draft = self.editor.receipt(cx);
        let trigger = inline_trigger::derive(&draft.text, selection, false)?;
        Some((draft, trigger))
    }

    fn drop_backend_files(&mut self, epoch: u64, payload: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        let paths = payload.paths();
        if self.blocked || !window.is_visible() || !window.is_window_active()
            || !self.attachment_scope_matches(Some(epoch))
            || gpui_base::active_focus_trap(window, cx).is_some()
            || paths.is_empty()
        { return; }
        {
            let picker = self.picker.borrow();
            if picker.is_busy() || picker.closing() { return; }
        }
        if self.editor.has_preedit(window, cx) { return; }
        let Some((route, selection)) = self.backend_media_scope() else { return; };
        cx.emit(BackendFileSelection { picker_id: None, epoch, picked: BackendPickedFiles {
            route: route.into(), selection, draft: self.editor.receipt(cx), paths: paths.to_vec(), dropped: true,
        } });
    }

    fn retire_backend_media_gesture(&mut self) {
        self.backend_media_epoch = self.backend_media_epoch.wrapping_add(1);
        self.attachment_press = None;
        self.attachment.borrow_mut().hover(false);
    }

    fn set_backend_media_selection(&mut self, selection: Option<u64>) -> bool {
        let selection = selection.filter(|_| self.active_backend_route().is_some());
        if self.backend_media_selection == selection { return false; }
        self.backend_media_selection = selection;
        self.retire_backend_media_gesture();
        if selection.is_none() { self.attachment.borrow_mut().geometry = None; }
        true
    }

    fn attachment_scope_matches(&self, epoch: Option<u64>) -> bool {
        match epoch {
            None => self.editor_backend().is_none(),
            Some(epoch) => epoch == self.backend_media_epoch && !self.editor_frozen() && self.backend_media_scope().is_some(),
        }
    }

    fn can_select_attachment(&mut self, epoch: Option<u64>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.attachment_scope_matches(epoch) && !self.blocked && window.is_visible() && window.is_window_active() && !cx.has_active_drag()
            && gpui_base::active_focus_trap(window, cx).is_none() && !self.picker.borrow().is_busy()
            && !self.picker.borrow().closing()
            && !self.composition_blocks(true, window, cx)
    }

    fn press_attachment(&mut self, epoch: Option<u64>, event: &gpui::MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.prevent_default(); // Keep the editor's caret/IME owner.
        let armed = event.button == gpui::MouseButton::Left && self.can_select_attachment(epoch, window, cx);
        self.attachment_press = armed.then_some(event.position);
        if !armed { cx.stop_propagation(); }
    }

    fn select_attachment(&mut self, epoch: Option<u64>, event: &gpui::ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let press = self.attachment_press.take();
        if !primary_activation(event) || matches!(event, gpui::ClickEvent::Mouse(click) if press != Some(click.down.position))
            || !self.can_select_attachment(epoch, window, cx) { return; }
        let backend_capture = if let Some(epoch) = epoch {
            let Some((route, selection)) = self.backend_media_scope() else { return; };
            Some((epoch, route.to_owned(), selection, self.editor.receipt(cx)))
        } else { None };
        let Some(id) = self.picker.borrow_mut().start(crate::system::file_picker::Mode::Files, window) else { return; };
        self.slash.dismiss();
        let session = if backend_capture.is_none() {
            self.picker_route = self.route.clone().map(|route| (route, id));
            self.route.as_ref().and_then(|(bot, route)| (!bot).then(|| route.clone()))
        } else { None };
        if let Some(route) = &session {
            cx.emit(SessionPickerEvent { route: route.clone(), status: (id, PickerPhase::Waiting) });
        }
        self.editor.scroll.set_animation_enabled(false);
        self.attachment.borrow_mut().selection_started();
        let picker = self.picker.clone();
        let attachment = self.attachment.clone();
        cx.spawn_in(window, async move |this, cx| {
            let outcome = crate::system::file_picker::wait_for_selection(&picker, id).await;
            match &outcome {
                Some(PickerOutcome::Selected(_) | PickerOutcome::Cancelled) => attachment.borrow_mut().selection_finished(),
                Some(PickerOutcome::Unknown(_)) => eprintln!("[oneiron-native] file chooser reply unknown; original request retained"),
                None => return,
            }
            let _ = this.update_in(cx, |_, window, cx| {
                if let (Some((epoch, route, selection, draft)), Some(PickerOutcome::Selected(paths))) = (backend_capture, outcome) {
                    cx.emit(BackendFileSelection { picker_id: Some(id), epoch, picked: BackendPickedFiles { route, selection, draft, paths, dropped: false } });
                }
                // Preserve focus and deliver the phase to its original route, even when hidden.
                if let (Some(route), Some(phase)) = (session, picker.borrow().phase(id)) {
                    cx.emit(SessionPickerEvent { route, status: (id, phase) });
                }
                cx.notify();
                window.refresh();
            });
        }).detach();
        cx.notify();
        window.refresh();
    }

    fn backend_slot(&self, route: &str) -> Option<&EditorSlot> {
        self.backend?;
        if route.is_empty() { return None; }
        if matches!(&self.editor_key, EditorKey::Backend(Some(current)) if current == route) {
            return Some(&self.editor);
        }
        self.parked.get(&EditorKey::Backend(Some(route.to_owned())))
    }

    fn backend_slot_mut(&mut self, route: &str) -> Option<&mut EditorSlot> {
        self.backend?;
        if route.is_empty() { return None; }
        if matches!(&self.editor_key, EditorKey::Backend(Some(current)) if current == route) {
            return Some(&mut self.editor);
        }
        self.parked.get_mut(&EditorKey::Backend(Some(route.to_owned())))
    }

    fn retire_sender(&mut self) {
        self.sender_scope = self.sender_scope.wrapping_add(1);
        self.sender_press = None;
        self.retire_sender_hover();
    }

    fn retire_sender_hover(&mut self) {
        self.sender_hover = Default::default();
        if let Some(frame) = &self.sender_published { sender_button::retire_lights(frame); }
    }

    // Presentation only; the press/IME admission below is unchanged.
    fn sender_hover_enabled(&self, window: &Window, cx: &App) -> bool {
        self.oneiron && (self.forced_colors || self.sender_scratch.is_some()) && !self.blocked
            && window.is_visible() && window.is_window_active() && !cx.has_active_drag()
            && gpui_base::active_focus_trap(window, cx).is_none() && {
                let picker = self.picker.borrow();
                !picker.is_busy() && !picker.closing()
            }
    }

    fn can_activate_sender(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let active = window.is_visible() && window.is_window_active();
        #[cfg(test)]
        let active = active || self.headless_sender;
        !self.blocked && self.active_backend_route().is_some()
            && active && !cx.has_active_drag()
            && gpui_base::active_focus_trap(window, cx).is_none() && !self.picker.borrow().is_busy()
            && !self.picker.borrow().closing() && !self.composition_blocks(true, window, cx)
    }

    fn editor_key_down(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.model_search.is_some() { return; }
        self.editor.scroll.cancel();
        if self.submit_editor(event, window, cx) {
            window.prevent_default();
            cx.stop_propagation();
        }
    }

    fn editor_submit_action(&self, text: &str) -> Option<SenderAction> {
        classify_editor_submit(self.backend?, self.backend_command_admitted && !self.editor_frozen(),
            self.editor.revision.get(), text, !self.editor.media.is_empty())
    }

    /// Shared by the Textarea and the slash capture; true also consumes a
    /// desktop command whose admission declined to emit an action.
    fn submit_editor(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let stroke = &event.keystroke;
        if self.model_search.is_some() || self.active_backend_route().is_none()
            || !matches!(stroke.key.as_str(), "enter" | "tab") || event.is_held || event.prefer_character_input
            || stroke.modifiers.modified() || stroke.modifiers.shift || stroke.modifiers.function
            || !self.editor.input.read(cx).focus_handle(cx).is_focused(window) { return false; }
        let text = self.editor.input.read(cx).value();
        let action = self.editor_submit_action(&text);
        if (action.is_none() && !desktop_command(&text)) || !self.can_activate_sender(window, cx) { return false; }
        if stroke.key == "tab" {
            if !matches!(action, Some(SenderAction::Send)) { return false; }
            let route = self.active_backend_route().unwrap().to_owned();
            cx.emit(BackendComposerEvent::Send { route, draft: self.editor.receipt(cx), queue: true });
        } else if let Some(action) = action { self.emit_backend_action(action, cx); }
        true
    }

    fn sender_action(&self, cx: &App) -> Option<SenderAction> {
        if self.model_search.is_some() { return None; }
        self.active_backend_route()?;
        classify_sender(self.backend?, self.backend_command_admitted && !self.editor_frozen(),
            self.editor.revision.get(), &self.editor.input.read(cx).value(), !self.editor.media.is_empty())
    }

    fn emit_backend_action(&mut self, action: SenderAction, cx: &mut Context<Self>) {
        let Some(route) = self.active_backend_route().map(str::to_owned) else { return; };
        let event = match action {
            SenderAction::Send => BackendComposerEvent::Send { route, draft: self.editor.receipt(cx), queue: false },
            SenderAction::Command(_) => {
                self.slash.dismiss();
                self.sender_press = None;
                cx.notify();
                BackendComposerEvent::Command { route, draft: self.editor.receipt(cx) }
            }
            SenderAction::Stop => BackendComposerEvent::Stop { route },
        };
        cx.emit(event);
    }

    fn press_sender(&mut self, scope: u64, action: Option<SenderAction>, event: &gpui::MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.prevent_default(); // Preserve the editor's caret/IME owner.
        self.sender_press = action.filter(|&action| self.sender_scope == scope
            && event.button == gpui::MouseButton::Left && Some(action) == self.sender_action(cx)
            && self.can_activate_sender(window, cx)).map(|action| (scope, action, event.position));
        if self.sender_press.is_none() { cx.stop_propagation(); }
    }

    fn activate_sender(&mut self, scope: u64, action: Option<SenderAction>, event: &gpui::ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let press = self.sender_press.take();
        let Some(action) = action else { return; };
        if scope != self.sender_scope || !primary_activation(event)
            || matches!(event, gpui::ClickEvent::Mouse(click) if press != Some((scope, action, click.down.position)))
            || Some(action) != self.sender_action(cx) || !self.can_activate_sender(window, cx) { return; }
        self.emit_backend_action(action, cx);
    }

    fn handle_local_submit(&mut self, _: &gpui::ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.blocked { return; }
        let composing = self.editor.input.update(cx, |state, cx| state.marked_text_range(window, cx).is_some());
        if !composing {
            eprintln!("[oneiron-native] send disabled; local draft retained");
        }
    }
}

impl Render for ComposerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.editor.saw_preedit = self.editor.input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some());
        self.update_scroll_gate(window, cx, self.editor.saw_preedit);
        if let Some(search) = &mut self.model_search {
            search.saw_preedit = search.input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some());
            self.attachment.borrow_mut().geometry = None;
        }
        if let Some(search) = &self.model_search { return self.render_model_search(search); }
        let attachment_geometry = self.attachment.clone();
        let frame = self.attachment.borrow().frame;
        let backend = self.editor_backend();
        let attachment_epoch = backend.map(|_| self.backend_media_epoch);
        let attachment_visible = backend.is_none() || self.backend_media_scope().is_some();
        let scope = self.sender_scope;
        let action = self.sender_action(cx);
        let sender_disabled = backend.is_some() && action.is_none();
        let send_text = if self.oneiron_home { "开始对话" } else { "发送" };
        let (sender_label, sender_text) = match (action, backend) {
            (Some(SenderAction::Command(_)), _) => ("执行桌面命令", Some("执行")),
            (Some(SenderAction::Stop), _) => ("停止", Some("停止")),
            (_, None) if self.oneiron_home => ("开始对话（待接入）", None),
            (_, None) => ("发送（待接入）", None),
            (_, Some(BackendComposerAdmission::Unavailable)) => ("发送不可用", Some("不可用")),
            (_, Some(BackendComposerAdmission::Ready)) if sender_disabled && desktop_command(&self.editor.input.read(cx).value()) => ("桌面命令不可用", Some("不可用")),
            _ => (send_text, None),
        };
        let pixel = self.oneiron;
        let narrow = window.viewport_size().width < px(620.);
        let button_size = if pixel { px(30.) } else { composer_px(38.) };
        let hover_enabled = !sender_disabled && self.sender_hover_enabled(window, cx);
        let now = self.oneiron_clock.elapsed().as_secs_f64();
        let gain = if hover_enabled && !self.forced_colors {
            if !window.is_window_hovered() { self.sender_hover.set(false, now); }
            let (gain, moving) = self.sender_hover.sample(now, cx.reduce_motion());
            if moving { window.request_animation_frame(); }
            gain
        } else {
            self.retire_sender_hover();
            0.
        };
        let mut sender_highlight = rgb(0xffcaa6);
        sender_highlight.a = gain;
        let sender_ink = if self.forced_colors { rgb(0xffffff) } else if pixel && (sender_disabled || self.blocked) { rgb(0x84766d) }
            else if pixel { rgb(0xff873c).blend(sender_highlight) } else { rgb(0xffffff) };
        // Keep the nominal gaps, but yield them before the caret's minimum
        // column when the dock gives Chat a narrow pane.
        let gap = || div().w(if pixel { px(if narrow { 7. } else { 14. }) } else { composer_px(16.) }).flex_shrink_1();
        div().relative().w_full().min_h(px(if pixel { oneiron::EDITOR_HEIGHT } else { COMPOSER_MIN_HEIGHT }))
            .flex().items_center()
            .px(if pixel { px(16.) } else { composer_px(16.) })
            .py(if pixel { px(9.) } else { composer_px(COMPOSER_ROW_PADDING) })
            .when(attachment_visible, |row| row.child(
                div().relative().size(button_size).flex_none().child(
                    Button::new(attachment_epoch.map_or_else(|| ElementId::from("composer-attachment"), |epoch| ElementId::from(("backend-composer-attachment", epoch))))
                        .disabled(self.blocked || self.editor_frozen() || {
                            let picker = self.picker.borrow();
                            picker.is_busy() || picker.closing()
                        })
                        .absolute().inset_0().size_full().rounded_full()
                        .when(self.forced_colors, |button| button.border_1().border_color(rgb(0xffffff)))
                        .focus_visible(|style| style.border_2().border_color(rgb(0xffffff)))
                        .flex().items_center().justify_center()
                        .cursor_pointer().accessibility_label(if backend.is_none() { "选择本地附件（仅本地）" } else { "选择本地附件" })
                        .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                            if this.blocked || !this.attachment_scope_matches(attachment_epoch) { return; }
                            let mut control = this.attachment.borrow_mut();
                            control.hover(*hovered);
                            cx.notify();
                            window.refresh();
                        }))
                        .capture_any_mouse_down(cx.listener(move |this, event, window, cx| this.press_attachment(attachment_epoch, event, window, cx)))
                        .on_click(cx.listener(move |this, event, window, cx| this.select_attachment(attachment_epoch, event, window, cx))),
                ).child(
                    canvas(move |measured, _, _| {
                        let geometry = ButtonGeometry::new(measured, if pixel { px(18.) } else { composer_px(24.) }, frame);
                        attachment_geometry.borrow_mut().geometry = (!pixel).then_some(geometry);
                        geometry
                    }, |_, geometry, window, _| {
                        paint_icon(ControlIcon::Plus, geometry.icon, geometry.frame.rotation, geometry.frame.scale, window);
                    }).absolute().inset_0().size_full(),
                ),
            )
            .child(gap())
            .child(div().w(if pixel { px(1.) } else { composer_px(1.) }).h(if pixel { px(23.) } else { composer_px(24.) }).flex_none()
                .bg(rgb(if pixel { 0x333336 } else { 0x9baeb0 })))
            .child(gap()))
            .child(
                div().relative().flex_1().min_w(composer_px(24.)).text_size(if pixel { px(21.) } else { composer_px(16.) })
                    .when_some(attachment_epoch.filter(|_| attachment_visible && !self.blocked && !self.editor_frozen()), |editor, epoch| {
                        editor.on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx|
                            this.drop_backend_files(epoch, paths, window, cx)))
                    })
                    .text_color(rgb(0xe8f4f5))
                    .when(self.model_search.is_none() && self.active_backend_route().is_some()
                        && matches!(self.editor_submit_action(&self.editor.input.read(cx).value()), Some(SenderAction::Send)),
                        |d| d.key_context("OneironQueueInput"))
                    .capture_key_down(cx.listener(Self::editor_key_down))
                    .child(self.editor.scroll.editor_wheel_boundary())
                    .child(Textarea::new(&self.editor.input))
                    .child(self.editor.scroll.wheel_listener(false, {
                        let input = self.editor.input.clone();
                        move |cx| input.read(cx).line_height()
                    })),
            )
            .child(gap())
            .child(
                Button::new(if backend.is_some() { ElementId::from(("backend-composer-sender", scope)) } else { ElementId::from("composer-send") })
                    .disabled(self.blocked || sender_disabled)
                    .when(!pixel, |button| button.size(composer_px(44.)).rounded_full())
                    .when(pixel, |button| button.h(px(38.)).w(px(if narrow { 90. } else { 142. })).max_w(gpui::relative(0.3)))
                    .flex_none()
                    .bg(if self.forced_colors { rgb(0x000000) } else if pixel { gpui::rgba(0x00000000) } else if sender_disabled { rgb(0x475456) } else { rgb(0xdcb98a) })
                    .when(self.forced_colors, |button| button.border_1().border_color(rgb(0xffffff)))
                    .focus_visible(|style| style.border_2().border_color(rgb(0x005fcc)))
                    .flex().items_center().justify_center()
                    .text_color(sender_ink)
                    .when(hover_enabled && self.forced_colors, |b| b.hover(|s| s.font_weight(gpui::FontWeight::BOLD)))
                    .when(hover_enabled && !self.forced_colors, |b| b.on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                        if this.sender_scope != scope || action != this.sender_action(cx) || !this.sender_hover_enabled(window, cx) { return; }
                        let over = *hovered && window.is_window_hovered();
                        if this.sender_hover.set(over, this.oneiron_clock.elapsed().as_secs_f64()) { cx.notify(); }
                    })))
                    .when(!sender_disabled, |button| button.cursor_pointer())
                    .accessibility_label(sender_label)
                    .when(backend.is_some(), |button| button.capture_any_mouse_down(cx.listener(move |this, event, window, cx| {
                        this.press_sender(scope, action, event, window, cx);
                    })))
                    .on_click(cx.listener(move |this, event, window, cx| {
                        if backend.is_some() { this.activate_sender(scope, action, event, window, cx); }
                        else if this.editor_backend().is_none() { this.handle_local_submit(event, window, cx); }
                    }))
                    .child(match sender_text {
                        None if pixel => sender_button::content(send_text, narrow, sender_ink, gain, self.sender_scratch.clone()).into_any_element(),
                        Some(text) if pixel => div().text_size(px(18.)).child(text).into_any_element(),
                        Some(text) => div().text_size(composer_px(12.)).child(text).into_any_element(),
                        None => control_icon(composer_px(25.), ControlIcon::ArrowUp).into_any_element(),
                    }),
            )
            // Keep the actual editor laid out while blocking its pointer handlers.
            .when(self.blocked, |d| d.child(div().absolute().inset_0().size_full().occlude()))
    }
}

#[cfg(test)]
mod tests;

use crate::chat_view::{CHAT_TAB, COMPACT_HEADER_HEIGHT, ChatGlassFrame, ChatFrameState, ChatView, PickerStatus, StatusAction, StatusPointer, StatusSpace, HEADER_HEIGHT, local_draft_id};

/// One measured face for both sections. Only this outline represents the
/// composer in forced colors; it takes no layout space or input events.
pub(super) fn composer_shell(bounds: ComposerBounds, forced: bool, shape: ComposerShape, status: Option<AnyElement>, editor: impl IntoElement) -> gpui::Div {
    div().relative().w_full().max_w(shape.max_width()).min_h(px(COMPOSER_MIN_HEIGHT)).max_h_full().flex_none()
        .flex().flex_col().rounded(px(shape.radius)).overflow_hidden()
        .child(canvas(move |measured, window, _| {
            *bounds.borrow_mut() = shape.measure(measured).clipped(window.content_mask().bounds,
                Bounds::new(point(px(0.), px(0.)), window.viewport_size()));
        }, |_, _, _, _| {})
            .absolute().inset_0().size_full()
            .when(forced, |surface| surface.rounded(px(shape.radius)).bg(rgb(0x000000))
                .border_1().border_color(rgb(0xffffff))))
        .children(status)
        .child(editor)
}

// The content column starts under the topbar's reserved 91 logical pixels.
const TOPBAR_RESERVE: f32 = crate::topbar::TOPBAR_HEIGHT;

fn status_header_height(content_height: f32) -> Option<f32> {
    let available = content_height - COMPOSER_MIN_HEIGHT - 1.;
    if available >= HEADER_HEIGHT { Some(HEADER_HEIGHT) }
    else if available >= COMPACT_HEADER_HEIGHT { Some(COMPACT_HEADER_HEIGHT) }
    else { None }
}

struct ComposerBudget {
    bottom: f32,
    editor: f32,
}

impl ComposerBudget {
    fn new(content_height: f32, header: Option<f32>) -> Self {
        let status = header.unwrap_or(0.);
        let bottom = (content_height - COMPOSER_MIN_HEIGHT - status - 8.)
            .clamp(1., COMPOSER_BOTTOM_MARGIN);
        let editor = content_height - bottom - status;
        Self { bottom, editor }
    }
    fn rows(&self, line: f32, padding: f32, limit: usize) -> usize {
        (((self.editor - padding) / line).floor() as usize).max(1).min(limit)
    }
}

#[cfg(all(test, target_os = "linux"))]
mod shell_test;

/// Transparent Chat pane layout; the composer entity stays alive across renders.
/// The host can wrap this view and attach its own event handlers to the wrapper;
/// this view reserves no F12 or tuning-panel bindings.
pub struct MainView {
    composer: Entity<ComposerView>,
    bounds: ComposerBounds,
    editor_height: Rc<Cell<Pixels>>,
    media_click: Option<(String, gpui::Task<()>)>,
    thumbnails: HashMap<String, Option<std::sync::Arc<gpui::RenderImage>>>,
    picker_row_height: Rc<Cell<Option<(bool, Pixels)>>>,
    _picker_activity: Subscription,
    _backend_composer_event: Subscription,
    _backend_picker_completion: Subscription,
    _slash_observer: Subscription,
    slide: ScalarTransition,
    hosted_page_motion: bool,
    clock: MotionClock,
    started: Instant,
    progress: f32,
    section: Option<&'static str>,
    settings_body: Option<Entity<crate::business_workbench::BusinessWorkbench>>,
    settings_preview: Option<Entity<pion_native_dev::p4_preferences::PreferencesPanel>>,
    pub(crate) wallpaper_editor: Entity<crate::dot_background::ui::WallpaperEditor>,
    pub(crate) appearance: pion_native_dev::p4_preferences::AppearanceExtras,
    forced_colors: bool,
    settings: bool,
    panel_open: bool,
    restore_focus: bool,
    chat: ChatView,
    child: Option<Box<crate::chat_view::ChildTranscript>>,
    backend_panel: Option<Entity<crate::backend_interactions::InteractionPanel>>,
    pub(crate) requests: RequestGlass,
    chat_frame: ChatFrameState,
    chat_scratch: ChatFrameState,
    chat_tab: &'static str,
    chat_scope: u64,
    status_press: Option<(u64, StatusAction, gpui::Point<Pixels>)>,
    had_drawer_room: bool,
    had_picker_room: bool,
    command_input: bool,
    picker_frame: (f64, bool),
    picker_completion: Option<(crate::backend_models::ModelSearch, bool)>,
    had_header: bool,
    editor_rows: usize,
    row_limit: usize,
    sizing: resize::Sizing,
    run_meter: run_indicator::Meter,
    pane_height: Option<f32>,
    topbar_inset: Pixels,
    #[cfg(test)]
    headless_picker_input: Option<bool>,
    oneiron: bool,
    oneiron_home: bool,
    corner_focus: Rc<RefCell<oneiron::CornerFocus>>,
    corner_host_blocked: bool,
}

impl gpui::EventEmitter<crate::dot_background::WallpaperSettings> for MainView {}
impl gpui::EventEmitter<BackendComposerEvent> for MainView {}
impl gpui::EventEmitter<BackendPickedFiles> for MainView {}
impl gpui::EventEmitter<crate::chat_view::MarkdownLinkIntent> for MainView {}
impl gpui::EventEmitter<crate::chat_view::SessionControlRequest> for MainView {}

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

    fn retire_corner_focus(&self) {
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
                let package: serde_json::Value = serde_json::from_str(include_str!("../../../package.json"))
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

    fn content_height(&self, window: &Window) -> f32 {
        self.pane_height.unwrap_or_else(|| window.viewport_size().height.as_f32() - TOPBAR_RESERVE)
    }

    fn pane_too_short(&self) -> bool {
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
    pub(super) fn workspace_focus_available(&self) -> bool {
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

    fn update_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
