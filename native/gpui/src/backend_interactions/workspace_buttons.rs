//! One frame's activation identities for eagerly drawn controls and deferred model rows.
use super::*;

// Match the status drawer's scroll aperture: keep the
// layout slot, but omit clipped buttons from paint, hit testing and Tab order.
pub(super) struct DrawerButton {
    pub(super) child: AnyElement,
    visible: Rc<Cell<bool>>,
    panel: gpui::WeakEntity<InteractionPanel>,
    hover_key: HoverKey,
    action: WorkspaceAction,
    command_generation: Option<u64>,
    needs_retire: bool,
}

impl DrawerButton {
    pub(super) fn track_press(&mut self, key: Option<(Activation, WorkspaceAction, KeyboardButton)>, picker: Option<WorkspaceAction>) {
        self.needs_retire |= key.is_some_and(|(activation, action, _)| activation == self.hover_key.1 && action == self.action)
            || picker == Some(self.action);
    }
}

impl IntoElement for DrawerButton {
    type Element = Self;
    fn into_element(self) -> Self { self }
}

impl Element for DrawerButton {
    type RequestLayoutState = ();
    type PrepaintState = bool;

    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> bool {
        let visible = !window.content_mask().bounds.intersect(&bounds).is_empty();
        let was_visible = self.visible.replace(visible);
        let needs_retire = std::mem::take(&mut self.needs_retire);
        if visible {
            self.child.prepaint(window, cx);
        } else if was_visible || needs_retire {
            let panel = self.panel.clone();
            let key = self.hover_key.clone();
            let action = self.action;
            let command_generation = self.command_generation;
            cx.defer(move |cx| {
                let _ = panel.update(cx, |view, cx| {
                    if command_generation.is_some_and(|generation| generation != view.gesture_generation(action)) { return; }
                    if view.picker_press.as_ref().is_some_and(|(target, _)| target.request.action == action
                        && target.request.revision == key.1.incarnation) {
                        view.picker_press = None;
                    }
                    if view.workspace_key_press.is_some_and(|(activation, pressed, _)| activation == key.1 && pressed == action) {
                        view.workspace_key_press = None;
                    }
                    let hover = if command_generation.is_some() { &mut view.command_hover } else { &mut view.queue_hover };
                    if hover.get(&key).is_some_and(Hover::is_lit) {
                        hover.remove(&key);
                        cx.notify();
                    }
                });
            });
        }
        visible
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), visible: &mut bool, window: &mut Window, cx: &mut App) {
        if *visible { self.child.paint(window, cx); }
    }
}

pub(super) struct WorkspaceButtons {
    pub(super) key: Key,
    pub(super) model_search: Option<ModelSearch>,
    pub(super) cursor: Option<usize>,
    pub(super) scope_generation: u64,
    pub(super) input_generation: u64,
    pub(super) auth_input_generation: u64,
    pub(super) other_command_generation: Option<u64>,
}

impl WorkspaceButtons {
    pub(super) fn build(&self, buttons: &mut ButtonFrame<'_>, action: &WorkspaceAction, label: &SharedString,
        revision: u64, disabled: bool, focus: Option<&FocusHandle>, window: &mut Window, cx: &mut Context<InteractionPanel>,
    ) -> DrawerButton {
        let Self { ref key, model_search, cursor, scope_generation, input_generation,
            auth_input_generation, other_command_generation } = *self;
        let palette = buttons.palette;
        let c = palette.colors();
        let external = matches!(buttons.surface, Surface::External);
        let auth = action.is_auth();
        let submit_text = *action == WorkspaceAction::SubmitAuthText;
        let check_ime = auth || action.is_queue() || action.is_command_drawer();
        let request = WorkspaceRequest { revision, action: *action };
        let picker_target = matches!(action, WorkspaceAction::Model(..))
            .then(|| PickerTarget { request, label: label.clone() });
        let command_generation = if picker_target.is_some() { buttons.command_generation } else { other_command_generation };
        let disabled = disabled || command_generation == Some(u64::MAX);
        let activation = Activation { scope_generation: if submit_text { auth_input_generation } else if auth { 0 } else { scope_generation },
            incarnation: request.revision, input_generation };
        let id = match action {
            WorkspaceAction::RetrySessions => "backend-retry-sessions", WorkspaceAction::RetryHistory => "backend-retry-history",
            WorkspaceAction::EarlierHistory => "backend-earlier-history", WorkspaceAction::LaterHistory => "backend-later-history",
            WorkspaceAction::RefreshGates => "backend-gates",
            WorkspaceAction::RetryDraft => "backend-draft-retry",
            WorkspaceAction::RetryDraftStart => "backend-start-retry",
            WorkspaceAction::CloneSession(..) => "backend-slash-clone-action",
            WorkspaceAction::ApproveTrust => "backend-trust",
            WorkspaceAction::DesktopDecision(_, yes, _) => if *yes { "desktop-accept" } else { "desktop-cancel" },

            WorkspaceAction::OpenModels => "backend-open-models",
            WorkspaceAction::Model(_, ModelAction::Choose(_) | ModelAction::Current(_)) => "backend-model-option",
            WorkspaceAction::Model(..) => "backend-model-action",
            WorkspaceAction::Resume(_, ResumeAction::Choose(_)) => "backend-resume-choice",
            WorkspaceAction::Resume(_, ResumeAction::Cancel) => "backend-resume-cancel",
            WorkspaceAction::OpenAuth => "backend-open-auth",
            WorkspaceAction::CloseAuth => "backend-close-auth",
            WorkspaceAction::Auth(..) => "backend-auth-action",
            WorkspaceAction::SubmitAuthText => AUTH_SUBMIT_ID,
            WorkspaceAction::QueueMove(..) => unreachable!("drop only"),

            WorkspaceAction::QueueRow(op, _) => op.id(),
            WorkspaceAction::RecoverQueueEdit(_) => "backend-queue-edit-recover",
        };
        let row_token = action.queue_row_token();
        let button_key = Key { id: match *action {
            WorkspaceAction::Resume(token, action) => format!("{id}-{token}-{action:?}"),
            WorkspaceAction::CloneSession(token, action) => format!("{id}-{token}-{action:?}"),
            WorkspaceAction::Model(_, action) => model_row_key(id, model_search, action),
            WorkspaceAction::Auth(token, action) => format!("{id}-{token}-{action:?}"),
            WorkspaceAction::RecoverQueueEdit(token) | WorkspaceAction::DesktopDecision(token, ..) => format!("{id}-{token}"),
            _ => row_token.map_or_else(|| id.to_owned(), |token| format!("{id}-{token}")),
        }, ..key.clone() };
        let hover_button_key = picker_target.as_ref().map(|target| Key {
            id: format!("{}-{:?}-{}", button_key.id, target.request.action, target.label), ..key.clone()
        });
        let current_model = matches!(action, WorkspaceAction::Model(_, ModelAction::Current(_)));
        let checked_key = action.checks_keyboard_press();
        let visible = Rc::new(Cell::new(external));
        let press_visible = visible.clone();
        let click_visible = visible.clone();
        let key_target = picker_target.clone();
        let pointer_target = picker_target.clone();
        let button = if auth {
            auth_layout::button(*action, &button_key.id, label, revision, !disabled, palette, window, cx)
        } else {
            buttons.button(hover_button_key.as_ref().unwrap_or(&button_key), activation, id, 0, label.clone(), disabled)
        };
        let button = button.when_some(focus, |button, focus| button.track_focus(focus))
            .when(id == "backend-model-option", |button| {
                let hint = command_drawer::model_accessibility_label(label);
                button.child(command_drawer::model_card_content(label, palette, current_model))
                    .tooltip(move |_, cx| cx.new(|_| crate::controls::StatusHint(hint.clone(), palette == NativePalette::Contrast)).into())
            })
            .when(current_model, |button| button.aria_selected(true)
                .when(palette == NativePalette::Contrast, |button| button.bg(rgb(c.raised)))
                .styles(|styles| styles.disabled(|style| style.opacity(1.))))
            .when(checked_key, |button| button
                // GPUI Button still owns the focused down/up conversion. This
                // witness rejects repeats and character-input (IME) keydowns.
                .capture_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    this.workspace_key_press = None;
                    if matches!(this.picker_press, Some((_, PickerPress::Key(_)))) { this.picker_press = None; }
                    if let Some(key) = workspace_key_down(event)
                        && !disabled && press_visible.get() && !window.default_prevented() && (auth || this.model.scope_generation == activation.scope_generation)
                        && command_generation.is_none_or(|generation| generation == this.gesture_generation(request.action))
                        && key_target.as_ref().is_none_or(|target| this.picker_target_current(target))
                        && this.accepts_workspace(activation, request, window)
                        && gpui_base::active_focus_trap(window, cx).is_none()
                        && (!check_ime || !this.question_composing(window, cx))
                        && (!submit_text || this.auth_submit_ready(activation, request, window, cx)) {
                        if let Some(target) = &key_target { this.picker_press = Some((target.clone(), PickerPress::Key(key))); }
                        else { this.workspace_key_press = Some((activation, request.action, key)); }
                    }
                }))
                .capture_key_up(cx.listener(move |this, event: &gpui::KeyUpEvent, _, _| {
                    if workspace_activation_key(&event.keystroke).is_none() {
                        this.workspace_key_press = None;
                        if matches!(this.picker_press, Some((_, PickerPress::Key(_)))) { this.picker_press = None; }
                    }
                })));
        let button = button.when(submit_text, |button| button
            // Capture before the button can take focus and end the editor's IME session.
            .capture_any_mouse_down(cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                this.auth_pointer_press = (event.button == MouseButton::Left && !window.default_prevented()
                    && this.auth_submit_ready(activation, request, window, cx)).then_some(activation);
            })));
        let pointer_visible = click_visible.clone();
        let button = button.when_some(pointer_target, |button, target| button
            .capture_any_mouse_down(cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                // The host captures the Composer IME gate before this listener.
                this.picker_press = (event.button == MouseButton::Left && !disabled && pointer_visible.get()
                    && command_generation == Some(this.command_generation) && this.accepts_workspace(activation, request, window)
                    && this.picker_target_current(&target) && gpui_base::active_focus_trap(window, cx).is_none()
                    && !this.question_composing(window, cx))
                    .then(|| (target.clone(), PickerPress::Mouse(event.position)));
            })));
        let resume = action.is_resume();
        let resume_visible = click_visible.clone();
        let button = button.when(resume, |button| button
            .capture_any_mouse_down(cx.listener(move |this, event: &gpui::MouseDownEvent, window, _| {
                // The drawer shell handles preedit before this capture.
                this.resume_pointer_press = (event.button == MouseButton::Left && !disabled
                    && resume_visible.get() && command_generation == Some(this.other_command_generation)
                    && this.accepts_workspace(activation, request, window))
                    .then_some((activation, request.action, event.position));
            })));
        let button = button.on_click(cx.listener(move |this, event, window, cx| {
            let picker_key = if let Some(target) = &picker_target {
                let press = match event {
                    ClickEvent::Mouse(click) => Some(PickerPress::Mouse(click.down.position)),
                    ClickEvent::Keyboard(click) => Some(PickerPress::Key(click.button)),
                    ClickEvent::Touch(_) => None, // GPUI's recognized tap is already complete.
                };
                let captured = this.picker_press.take();
                if press.is_some_and(|press| captured.as_ref().is_none_or(|(old, input)| old != target || *input != press))
                    || !this.picker_target_current(target) { return; }
                true
            } else { false };
            if resume {
                let press = this.resume_pointer_press.take();
                if let ClickEvent::Mouse(click) = event
                    && press != Some((activation, request.action, click.down.position)) { return; }
            }
            let press = this.workspace_key_press.take();
            let pointer = this.auth_pointer_press.take();
            let clicked = explicit_click(event) || match event {
                ClickEvent::Keyboard(click) if checked_key => {
                    (picker_key || press == Some((activation, request.action, click.button)))
                        && (auth || this.model.scope_generation == activation.scope_generation)
                        && gpui_base::active_focus_trap(window, cx).is_none()
                }
                ClickEvent::Keyboard(_) => request.action.is_history(),
                _ => false,
            };
            // Root rechecks workspace visibility, chooser and composer IME
            // before forwarding the same intent as a pointer activation.
            if !disabled && clicked && click_visible.get() && this.accepts_workspace(activation, request, window)
                && command_generation.is_none_or(|generation| generation == this.gesture_generation(request.action)
                    && gpui_base::active_focus_trap(window, cx).is_none())
                && (!check_ime || !this.question_composing(window, cx)) {
                if submit_text {
                    if (matches!(event, ClickEvent::Keyboard(_))
                        || matches!(event, ClickEvent::Mouse(_)) && pointer == Some(activation))
                        && this.auth_submit_ready(activation, request, window, cx) {
                        this.emit_auth_submit(activation, request, cx);
                    }
                } else {
                    if matches!(request.action, WorkspaceAction::CloseAuth | WorkspaceAction::Auth(_, AuthAction::Cancel)) {
                        this.clear_auth_text(cx);
                    }
                    cx.emit(request);
                }
            }
        }));
        let button_id = if submit_text {
            format!("{}-{}-{input_generation}-{auth_input_generation}", button_key.id, request.revision)
        } else if auth {
            format!("{}-{}-{input_generation}", button_key.id, request.revision)
        } else if matches!(action, WorkspaceAction::Model(..)) {
            format!("{}-{}-{scope_generation}-{input_generation}", button_key.id, request.revision)
        } else if let Some(generation) = command_generation {
            format!("{}-{}-{scope_generation}-{input_generation}-{generation}", button_key.id, request.revision)
        } else {
            format!("{}-{}", button_key.id, request.revision)
        };
        let hover_key = (hover_button_key.unwrap_or(button_key), activation, id, 0);
        let child = div().id(button_id).when(id == "backend-model-option", |row| {
            row.relative().min_w_0().size_full().when(palette != NativePalette::Contrast, |row| {
                let lift = buttons.current.get(&hover_key).map_or(0., |hover| hover.displayed);
                row.child(command_drawer::model_glass(lift))
            })
        }).child(button).when(id == "backend-model-option" && buttons.active, |row| {
            let selected = cursor.is_some() && action.model_row_index() == cursor;
            let key = (hover_key.0.clone(), activation, MODEL_CURSOR, 0);
            let previous = buttons.previous.remove(&key);
            if !selected && previous.is_none() { return row; }
            let mut light = previous.unwrap_or_default();
            let moving = light.sample(selected, buttons.now, buttons.immediate || palette == NativePalette::Contrast);
            if !selected && !moving { return row; }
            buttons.animating |= moving;
            let gain = light.displayed;
            buttons.current.insert(key, light);
            row.child(command_drawer::keyboard_ring(palette, selected, gain))
        });
        let needs_retire = buttons.current.get(&hover_key).is_some_and(Hover::is_lit);
        DrawerButton {
            child: Projected(child).into_any_element(), visible, panel: cx.weak_entity(), hover_key,
            action: *action, command_generation, needs_retire,
        }
    }
}
