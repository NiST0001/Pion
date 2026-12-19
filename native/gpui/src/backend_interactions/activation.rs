//! Press identity and input admission across window, selection and control updates.
use super::*;

pub(super) fn workspace_activation_key(stroke: &Keystroke) -> Option<KeyboardButton> {
    if stroke.modifiers.modified() || stroke.modifiers.shift || stroke.modifiers.function { return None; }
    match stroke.key.as_str() {
        "enter" => Some(KeyboardButton::Enter),
        "space" => Some(KeyboardButton::Space),
        _ => None,
    }
}

pub(super) fn workspace_key_down(event: &gpui::KeyDownEvent) -> Option<KeyboardButton> {
    if event.is_held || event.prefer_character_input { return None; }
    workspace_activation_key(&event.keystroke)
}

pub(super) fn explicit_click(event: &ClickEvent) -> bool {
    matches!(event, ClickEvent::Mouse(click) if click.down.button == MouseButton::Left && click.up.button == MouseButton::Left)
        || matches!(event, ClickEvent::Touch(_))
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct PickerTarget {
    pub(super) request: WorkspaceRequest,
    pub(super) label: SharedString,
}

impl PickerTarget {
    fn available(&self, controls: &WorkspaceControls, query: &str) -> bool {
        let action = self.request.action;
        let WorkspaceAction::Model(token, _) = action else { return false; };
        controls.revision == self.request.revision && controls.action_enabled(action)
            && controls.actions.iter().any(|(projected, _)| *projected == WorkspaceAction::Model(token, ModelAction::Close))
            && (!action.is_model_row() || command_drawer::matches_query(&self.label, query))
            && controls.actions.iter().any(|(projected, label)| *projected == action && *label == self.label)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum PickerPress { Mouse(gpui::Point<Pixels>), Key(KeyboardButton) }

impl InteractionPanel {
    pub(super) fn retire_input(&mut self, cx: &mut Context<Self>) {
        self.retire_clone_drawer();
        self.clear_auth_text(cx);
        self.set_auth_device_code(None, cx);
        // Retire old button identities without disturbing drafts or snapshot receipts.
        self.input_generation = self.input_generation.saturating_add(1);
        if let Some(queue) = self.controls.as_mut().and_then(|controls| controls.queue_detail.as_mut()) {
            for row in &mut queue.rows {
                if let Some(slots) = &mut row.buttons { *slots = QueueButtons::default(); }
            }
        }
        self.workspace_key_press = None;
        self.hover.clear();
        self.queue_hover.clear();
        self.pause_picker_input();
        cx.notify();
    }

    pub fn input_generation(&self) -> u64 { self.input_generation }

    pub(super) fn window_input_active(&self, window: &Window) -> bool {
        // The headless platform has no active/visible OS window. Only the
        // explicitly configured fixture substitutes those two platform bits.
        #[cfg(test)]
        if self.headless_input { return true; }
        window.is_visible() && window.is_window_active()
    }

    pub(super) fn accepts_input(&self, activation: Activation, window: &Window) -> bool {
        self.input_generation != u64::MAX && activation.input_generation == self.input_generation
            && self.window_input_active(window)
    }

    pub(super) fn accepts_workspace(&self, activation: Activation, request: WorkspaceRequest, window: &Window) -> bool {
        self.accepts_input(activation, window)
            && (!request.action.is_queue()
                || (self.model.active && self.model.scope_generation == activation.scope_generation))
            && (!(request.action == WorkspaceAction::OpenModels || request.action.is_command_drawer())
                || self.model.scope_generation == activation.scope_generation)
            && self.controls.as_ref().is_some_and(|current|
                current.revision_for(request.action) == request.revision && current.action_enabled(request.action)
                && if request.action == WorkspaceAction::SubmitAuthText {
                    current.auth_revision != u64::MAX && self.auth_input_generation != u64::MAX
                        && self.auth_input_generation == activation.scope_generation
                        && self.auth_editor.as_ref().is_some_and(|editor| current.auth_text.as_ref() == Some(&editor.challenge))
                } else if let WorkspaceAction::QueueRow(op, token) = request.action {
                    current.queue_detail.as_ref().is_some_and(|q| q.contains(op, token))
                } else {
                    current.actions.iter().any(|(action, _)| *action == request.action)
                })
    }

    pub(crate) fn question_composing(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.model.cards.values().filter_map(|card| card.input.as_ref())
            .any(|input| input.focus_handle(cx).is_focused(window)
                && input.update(cx, |s, cx| s.marked_text_range(window, cx).is_some()))
    }

    pub(super) fn retire_command_projection(&mut self) {
        self.command_generation = self.command_generation.saturating_add(1);
        self.picker_press = None;
        self.command_hover.clear();
        self.retire_other_command_projection();
    }

    fn retire_other_command_projection(&mut self) {
        self.other_command_generation = self.other_command_generation.saturating_add(1);
        self.resume_pointer_press = None;
        if self.workspace_key_press.is_some_and(|(_, action, _)| action.is_command_drawer()) {
            self.workspace_key_press = None;
        }
    }

    pub(super) fn gesture_generation(&self, action: WorkspaceAction) -> u64 {
        if matches!(action, WorkspaceAction::Model(..)) { self.command_generation }
        else { self.other_command_generation }
    }

    pub(super) fn picker_target_current(&self, target: &PickerTarget) -> bool {
        self.controls.as_ref().is_some_and(|controls| target.available(controls, &self.model_query))
    }

    pub(super) fn retain_picker_press(&mut self) {
        if self.picker_press.as_ref().is_some_and(|(target, _)| !self.picker_target_current(target)) {
            self.picker_press = None;
        }
    }

    pub fn set_controls(&mut self, controls: Option<WorkspaceControls>, cx: &mut Context<Self>) {
        if self.controls != controls {
            self.picker_presentation.invalidate_copy();
            if self.auth_editor.as_ref().is_some_and(|editor|
                controls.as_ref().filter(|controls| controls.auth_revision != u64::MAX)
                    .and_then(|controls| controls.auth_text.as_ref()) != Some(&editor.challenge)) {
                self.clear_auth_text(cx);
            }
            if self.controls.as_ref().map(|controls| controls.auth_revision) != controls.as_ref().map(|controls| controls.auth_revision) {
                self.auth_pointer_press = None;
                self.auth_submit = None;
            }
            let same_selection = self.controls.as_ref().map(|controls| controls.revision)
                == controls.as_ref().map(|controls| controls.revision);
            // An arriving thumbnail leaves an unchanged queue button's key press intact.
            self.workspace_key_press = self.workspace_key_press.filter(|(_, action, _)| {
                same_selection && matches!(*action, WorkspaceAction::QueueRow(op, token)
                    if controls.as_ref().and_then(|c| c.queue_detail.as_ref()).is_some_and(|q| q.contains(op, token)))
            });
            if let (Some(scale), Some(slider)) = (&self.thinking_scale, &mut self.thinking_slider) {
                let admits = |controls: &WorkspaceControls| controls.thinking_choices_enabled(scale);
                if !controls.as_ref().is_some_and(admits) {
                    slider.invalidate();
                }
            }
            let same_picker = same_selection && self.controls.as_ref().is_some_and(WorkspaceControls::picker_open)
                && controls.as_ref().is_some_and(WorkspaceControls::picker_open);
            let other_actions = |action: &WorkspaceAction| !matches!(action, WorkspaceAction::Model(..));
            if same_picker {
                if !self.controls.iter().flat_map(WorkspaceControls::command_actions).filter(|(action, _)| other_actions(action))
                    .eq(controls.iter().flat_map(WorkspaceControls::command_actions).filter(|(action, _)| other_actions(action))) {
                    self.retire_other_command_projection();
                }
            } else if !same_selection || !self.controls.iter().flat_map(WorkspaceControls::command_actions)
                .eq(controls.iter().flat_map(WorkspaceControls::command_actions)) {
                self.retire_command_drawer();
            }
            self.controls = controls;
            self.retain_picker_press();
            cx.notify();
        }
    }
}
