//! Compose the external request panel and the two inline status drawers.
use super::*;

impl Render for InteractionPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_for(Surface::External, window, cx)
    }
}

impl InteractionPanel {
    /// The next request starts at the top; arrivals behind it keep its scroll position.
    pub(crate) fn external_scroll_id(&self, window: &Window) -> Option<(ElementId, Option<InteractionKind>)> {
        let (arrival, request) = match self.model.front() {
            Some((key, _)) => (self.model.cards[key].arrival, Some(key.kind)),
            None if self.has_external_controls(window) => (0, None),
            None => return None,
        };
        Some((("backend-interactions-scroll", arrival).into(), request))
    }

    fn has_external_controls(&self, window: &Window) -> bool {
        let input_active = self.input_generation != u64::MAX && window.is_visible() && window.is_window_active();
        input_active && self.inline_references.as_ref().is_some_and(InlineReferenceControls::present)
            || self.controls.as_ref().is_some_and(|controls| {
                controls.auth_label.is_some()
                    || controls.recovery_notice().is_some()
                    || input_active && controls.auth_revision != u64::MAX && self.auth_input_generation != u64::MAX && controls.auth_text.is_some()
                    || controls.actions.iter().any(|(action, _)| action.is_external())
            })
    }

    pub(super) fn render_for(&mut self, surface: Surface, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let external = matches!(surface, Surface::External);
        let queue_only = matches!(surface, Surface::Queue(_));
        let command_only = matches!(surface, Surface::Command(_));
        let interactive = !matches!(surface, Surface::Queue(false) | Surface::Command(false));
        let command_generation = command_only.then_some(self.command_generation);
        let other_command_generation = command_only.then_some(self.other_command_generation);
        let request = if external { self.model.front().map(|(key, waiting)| (key.clone(), waiting)) } else { None };
        if external && request.is_none() && !self.has_external_controls(window) {
            self.hover.clear();
            return div();
        }
        let palette = if self.forced_colors { NativePalette::Contrast } else { self.palette };
        let c = palette.colors();
        let scope_generation = self.model.scope_generation;
        let input_generation = self.input_generation;
        let input_active = input_generation != u64::MAX && self.window_input_active(window);
        if external && input_active && self.auth_input_generation != u64::MAX && self.auth_editor.is_none()
            && let Some(challenge) = self.controls.as_ref().filter(|controls| controls.auth_revision != u64::MAX)
                .and_then(|controls| controls.auth_text.clone()) {
            self.auth_editor = Some(AuthEditor::new(challenge, window, cx));
        }
        let scale = self.thinking_scale.as_ref().filter(|scale| !scale.levels.is_empty()
            && self.controls.as_ref().is_some_and(|controls| controls.owns_thinking_scale(scale)));
        let thinking = scale.is_some() || self.model_search.as_ref()
            .is_some_and(|(_, search)| search.kind == ModelSearchKind::Thinking);
        let now = self.started.elapsed().as_secs_f64();
        let slider = if command_only {
            if let Some(scale) = scale {
                let enabled = interactive && input_active && self.command_generation != u64::MAX
                    && self.controls.as_ref().is_some_and(|controls| controls.thinking_choices_enabled(scale));
                let slider = self.thinking_slider.get_or_insert_with(|| ThinkingSlider::new(scale.clone(), self.command_generation, enabled, cx));
                slider.reproject(scale, enabled, cx);
                Some(slider.render(palette, now, self.picker_presentation.slider_space, window, cx))
            } else {
                self.thinking_slider = None;
                None
            }
        } else { None };
        let picker_open = command_only && self.controls.as_ref().is_some_and(WorkspaceControls::picker_open);
        let cards = picker_open.then(|| {
            let page = if thinking { ModelSearchKind::Thinking } else { ModelSearchKind::Model };
            self.picker_presentation.capture(page, self.controls.as_ref().unwrap(), &self.model_query, scale)
        });
        let model_search = self.model_search.as_ref().map(|(_, search)| *search);
        let cursor = self.picker_presentation.cursor;
        let auth_input_generation = self.auth_input_generation;
        let has_tickets = self.tickets.is_some();
        let hover = match surface {
            Surface::External => &mut self.hover,
            Surface::Queue(_) => &mut self.queue_hover,
            Surface::Command(_) => &mut self.command_hover,
        };
        let mut buttons = ButtonFrame {
            previous: std::mem::take(hover), current: hover,
            palette, now, immediate: cx.reduce_motion(),
            active: input_active && interactive, surface, command_generation, animating: false, panel: cx.weak_entity(),
        };
        let mut panel = div().w_full().flex().flex_col().gap_2();
        if let Some(controls) = &self.controls {
            let key = Key { epoch: 0, kind: InteractionKind::Permissions, id: "workspace".into() };
            let mut actions = div().id("backend-workspace-controls").flex().flex_wrap().gap_2();
            let mut has_actions = false;
            let mut commands = command_drawer::Body::default();
            let mut queue_actions = div().id("backend-queue-controls").flex().flex_wrap().gap_2();
            let mut has_queue = false;
            let queue_key = key.clone();
            let mut auth_layout = auth_layout::Layout::default();
            let auth_submit = (external && input_active && self.auth_editor.is_some()).then(||
                (WorkspaceAction::SubmitAuthText, SharedString::from("提交本次认证回复")));
            let workspace = workspace_buttons::WorkspaceButtons {
                key, model_search, cursor, scope_generation, input_generation, auth_input_generation, other_command_generation,
            };
            let blocked = !interactive || command_only && (!input_active || command_generation == Some(u64::MAX));
            for (action, label) in controls.actions.iter().filter(|(action, _)| match surface {
                Surface::External => action.is_external(),
                Surface::Queue(_) => action.is_queue(),
                Surface::Command(_) => action.is_command_drawer() && !action.is_model_row()
                    && !matches!(action, WorkspaceAction::Model(_, ModelAction::Close)),
            }).chain(auth_submit.iter()) {
                let mut button = workspace.build(&mut buttons, action, label, controls.revision_for(*action),
                    blocked || !controls.action_enabled(*action), None, window, cx);
                if !external {
                    button.track_press(self.workspace_key_press, self.picker_press.as_ref().map(|(target, _)| target.request.action));
                    if command_only {
                        commands.push(*action, button.into_any_element());
                    } else {
                        has_queue = true;
                        queue_actions = queue_actions.child(button);
                    }
                } else if action.is_auth() {
                    auth_layout.push(*action, label, button.child);
                } else {
                    has_actions = true;
                    actions = actions.child(button.child);
                }
            }
            if command_only {
                if buttons.animating { window.request_animation_frame(); }
                let choices = cards.map(|cards| {
                    let revision = controls.revision;
                    let immediate = buttons.immediate;
                    let active = buttons.active;
                    let panel = buttons.panel.clone();
                    // The eager header and lazy band share the existing hover map.
                    // Offscreen models never sample or retain a hover transition.
                    let mut previous = std::mem::take(&mut buttons.previous);
                    previous.retain(|(_, _, id, _), _| matches!(*id, "backend-model-option" | MODEL_CURSOR));
                    command_drawer::model_band(cards, move |rows, grid, window, cx| {
                        panel.update(cx, |panel, cx| {
                            if command_generation != Some(panel.command_generation) { return Vec::new(); }
                            let Some(controls) = &panel.controls else { return Vec::new(); };
                            if panel.picker_press.as_ref().is_some_and(|(target, _)| target.request.action.is_model_row()
                                && (!active || !rows.iter().any(|(action, label)| *action == target.request.action && *label == target.label))) {
                                panel.picker_press = None;
                            }
                            panel.picker_presentation.measure_grid(grid);
                            let focuses = &mut panel.model_row_focus;
                            let mut focus = std::mem::take(focuses);
                            let mut buttons = ButtonFrame { previous: std::mem::take(&mut previous), current: &mut panel.command_hover,
                                palette, now, immediate, active, surface, command_generation,
                                animating: false, panel: cx.weak_entity() };
                            let children = rows.iter().map(|(action, label)| {
                                let index = action.model_row_index().unwrap();
                                let handle = focus.remove(&index).unwrap_or_else(|| cx.focus_handle());
                                let disabled = blocked || !controls.action_enabled(*action);
                                let button = workspace.build(&mut buttons, action, label, revision, disabled, Some(&handle), window, cx);
                                focuses.insert(index, handle);
                                button.into_any_element()
                            }).collect();
                            if buttons.animating { window.request_animation_frame(); }
                            // Keep the focused handle alive when scrolled out, as
                            // before, without registering a clipped input target.
                            focuses.extend(focus.into_iter().filter(|(_, handle)| handle.is_focused(window)));
                            children
                        }).unwrap_or_default()
                    }).into_any_element()
                });
                return commands.render(controls, self.clone_label.as_ref(), palette, choices, slider);
            }
            if queue_only {
                let revision = controls.revision;
                let activation = Activation { scope_generation, input_generation, incarnation: revision };
                let body = queue_drawer::body(controls, has_queue.then_some(queue_actions), palette, interactive && input_active, window, cx,
                    |i, op, token, label, window, cx| {
                        let Some(token) = token else {
                            let button = buttons.button(&queue_key, activation, op.id(), i, label, true);
                            return Projected(div().id((op.id(), i)).child(button).into_any_element()).into_any_element();
                        };
                        let action = WorkspaceAction::QueueRow(op, token);
                        let mut button = workspace.build(&mut buttons, &action, &label, revision, blocked, None, window, cx);
                        button.track_press(self.workspace_key_press, None);
                        button.into_any_element()
                    });
                if buttons.animating { window.request_animation_frame(); }
                return body;
            }
            if let Some(label) = controls.recovery_notice() {
                panel = panel.child(div().text_size(px(12.)).text_color(rgb(c.text)).child(label.clone()));
            }
            let code = self.auth_device_code.as_ref().filter(|_| input_active && controls.auth_label.is_some());
            panel = panel.children(auth_layout.render(controls.auth_label.as_ref(), code, self.auth_editor.as_ref(), palette, cx));
            if has_actions { panel = panel.child(actions); }
        }
        if !external { return panel; }
        if let Some(controls) = self.inline_references.as_ref().filter(|r| input_active && r.present()) {
            let generation = controls.generation;
            let key = Key { epoch: 0, kind: InteractionKind::Permissions, id: "inline-reference".into() };
            let activation = Activation { scope_generation, incarnation: generation, input_generation };
            let mut references = div().id("backend-inline-references").w_full().flex().flex_col().gap_1();
            if let Some(status) = &controls.status {
                references = references.child(div().text_size(px(12.)).text_color(rgb(c.text)).child(status.clone()));
            }
            for (slot, (action, label)) in controls.actions.iter().enumerate() {
                let action = *action;
                let id = match action {
                    InlineReferenceAction::List => "reference-list",
                    InlineReferenceAction::Choose(..) => "reference-candidate",
                    InlineReferenceAction::Cancel => "reference-cancel",
                };
                let button = buttons.button(&key, activation, id, slot, label.clone(), false)
                    .focusable(false).tab_stop(false)
                    // Keep the open editor's caret and IME owner. The panel is pointer-only.
                    .on_click(cx.listener(move |this, event, window, cx| {
                        if explicit_click(event) && this.accepts_input(activation, window)
                            && this.model.scope_generation == scope_generation
                            && this.inline_references.as_ref().is_some_and(|current| current.generation == generation
                                && current.actions.iter().any(|(available, _)| *available == action))
                        {
                            cx.emit(InlineReferenceRequest { generation, action });
                        }
                    }));
                references = references.child(div().id(format!("{id}-{generation}-{slot}")).min_w_0().overflow_hidden().child(Projected(button)));
            }
            panel = panel.child(references);
        }
        for (key, waiting) in request.into_iter() {
            let busy = self.model.busy(&key);
            let unknown = self.model.unknown.contains(&key);
            let locked = busy || unknown || !input_active;
            let card = self.model.cards.get_mut(&key).unwrap();
            let activation = Activation { scope_generation, incarnation: card.incarnation, input_generation };
            let v = &card.request;
            let editable = key.kind == InteractionKind::Questions && (card.custom || matches!(field(v, "method"), "input" | "editor"));
            if editable && card.input.is_none() {
                let prefill = field(v, "prefill").to_string();
                let placeholder = if card.custom { "输入自定义回答…" } else { field(v, "placeholder") }.to_string();
                card.input = Some(cx.new(|cx| pion_native_dev::scroll::textarea(window, cx).default_value(prefill).placeholder(placeholder).auto_grow(2, 6).submit_on_enter(false)));
            }
            let (mut title, body) = match key.kind {
                InteractionKind::Permissions => permission::copy(v),
                InteractionKind::Questions => (field(v, "title").to_owned(), field(v, "message").to_owned()),
            };
            if waiting > 0 { title.push_str(&format!(" · 另有 {waiting} 项")); }
            let toggle = key.clone();
            let escape = key.clone();
            let mut view = div().id(format!("interaction-card-{}-{:?}-{}-{}-{scope_generation}-{input_generation}", key.epoch, key.kind, key.id, card.incarnation)).w_full().flex().flex_col().min_w_0().gap(px(6.)).p(px(16.)).text_size(px(18.)).line_height(px(26.))
                .relative().rounded(px(CARD_RADIUS)).text_color(rgb(c.text))
                .when(palette == NativePalette::Contrast, |d| d.bg(rgb(c.panel)).border_1().border_color(rgb(c.border)))
                .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" && this.accepts_input(activation, window)
                        && this.model.current(&escape, activation) && this.model.cards[&escape].expanded {
                        let card = this.model.cards.get_mut(&escape).unwrap();
                        if let Some(input) = card.input.as_ref().filter(|input| input.focus_handle(cx).is_focused(window)) {
                            if input.update(cx, |s, cx| s.marked_text_range(window, cx).is_some()) { return; }
                            window.blur(cx);
                        }
                        card.expanded = false;
                        cx.stop_propagation(); cx.notify();
                    }
                }))
                .child(buttons.button(&key, activation, "interaction-toggle", 0, format!("{}  {}", if card.expanded { "▾" } else { "▸" }, title), !input_active).map(Projected)
                    .on_click(cx.listener(move |this, event, window, cx| {
                        if !crate::controls::primary_activation(event) || !this.accepts_input(activation, window)
                            || !this.model.current(&toggle, activation) { return; }
                        let card = this.model.cards.get_mut(&toggle).unwrap();
                        if card.expanded && card.input.as_ref().is_some_and(|input| input.focus_handle(cx).is_focused(window)) {
                            window.blur(cx);
                        }
                        card.expanded = !card.expanded;
                        cx.notify();
                    })));
            if unknown { view = view.child(div().text_color(rgb(c.warm)).child("提交结果未确认；此请求已禁止重复提交。")); }
            if let Some(error) = card.error.filter(|_| !unknown) { view = view.child(div().text_color(rgb(c.warm)).child(error)); }
            if !card.expanded { panel = panel.child(view); continue; }
            if !body.trim().is_empty() {
                view = view.child(div().w_full().min_w_0().px_3().py_1().whitespace_normal().child(body));
            }
            if let Some(deadline) = v.get("timeoutAt").and_then(Value::as_i64) {
                let time = chrono::DateTime::from_timestamp_millis(deadline)
                    .map(|time| time.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string())
                    .unwrap_or_else(|| deadline.to_string());
                view = view.child(div().px_3().text_size(px(15.)).line_height(px(22.)).text_color(rgb(c.muted))
                    .child(format!("截止 {time}")));
            }
            let mut actions = crate::p4_models::panel_style::actions().w_full();
            let slot = |button: Projected<Button>| div().min_w_0().flex_basis(px(112.)).flex_grow(1.).child(button);
            if key.kind == InteractionKind::Permissions {
                let risks = permission::risks(v);
                if !risks.is_empty() {
                    view = view.child(div().px_3().text_color(rgb(c.warm)).child(risks));
                }
                for (label, resolution) in [("拒绝", "deny"), ("允许一次", "allow-once")] {
                    let k = key.clone();
                    let button = buttons.button(&key, activation, resolution, 0, label, locked || !has_tickets).map(Projected)
                        .on_click(cx.listener(move |this, event, window, cx| {
                            if explicit_click(event) { this.dispatch(&k, activation, json!(resolution), window, cx); }
                        }));
                    actions = actions.child(slot(button));
                }
                view = view.child(actions);
            } else {
                if field(v, "method") == "select" && !card.custom {
                    if let Some(options) = v["options"].as_array() { for (index, option) in options.iter().filter_map(Value::as_str).enumerate() {
                        let k = key.clone(); let choice = option.to_string();
                        let label = format!("{} {}", if card.choice.as_deref() == Some(option) { "●" } else { "○" }, option);
                        view = view.child(div().id(format!("interaction-option-{index}")).child(buttons.button(&key, activation, "choose-option", index, label, locked).map(Projected)
                            .on_click(cx.listener(move |this, event, window, cx| {
                                if !crate::controls::primary_activation(event) || !this.accepts_input(activation, window)
                                    || !this.model.current(&k, activation) || this.model.locked(&k) { return; }
                                if let Some(card) = this.model.cards.get_mut(&k).filter(|card| card.expanded && !card.custom) {
                                    if choice == CUSTOM && custom_allowed(&card.request) { card.custom = true; } else { card.choice = Some(choice.clone()); }
                                }
                                cx.notify();
                            }))));
                    } }
                }
                if editable { if let Some(input) = &card.input {
                    let contrast = palette == NativePalette::Contrast;
                    view = view.child(InputBase::new("interaction-answer").relative().w_full().p_2().rounded(px(8.)).border_0()
                        .when(contrast, |field| field.bg(rgb(c.surface)).border_1().border_color(rgb(c.border)))
                        .when(!contrast, |field| field.child(layer_surface(SurfaceLevel::RequestRaised, 8.)))
                        .focused(input.focus_handle(cx).is_focused(window))
                        .styles(|styles| styles.focused(|style| style.border_1().border_color(rgb(c.accent))
                            .when(contrast, |style| style.border_2())))
                        .child(Textarea::new(input)));
                } }
                if card.custom {
                    let k = key.clone();
                    view = view.child(buttons.button(&key, activation, "return-options", 0, "返回选项（保留草稿）", locked).map(Projected)
                        .on_click(cx.listener(move |this, event, window, cx| {
                            if !crate::controls::primary_activation(event) || !this.accepts_input(activation, window)
                                || !this.model.current(&k, activation) || this.model.locked(&k) { return; }
                            if let Some(card) = this.model.cards.get_mut(&k).filter(|card| card.expanded && card.custom) {
                                if card.input.as_ref().is_some_and(|input| input.focus_handle(cx).is_focused(window)) { window.blur(cx); }
                                card.custom = false;
                            }
                            cx.notify();
                        })));
                }
                if field(v, "method") == "confirm" {
                    for (label, confirmed) in [("确认", true), ("否", false)] { let k = key.clone();
                        let button = buttons.button(&key, activation, if confirmed { "confirm-yes" } else { "confirm-no" }, 0, label, locked || !has_tickets).map(Projected)
                            .on_click(cx.listener(move |this, event, w, cx| {
                                if explicit_click(event) { this.dispatch(&k, activation, json!({"confirmed":confirmed}), w, cx); }
                            }));
                        actions = actions.child(slot(button));
                    }
                } else { let k = key.clone();
                    let button = buttons.button(&key, activation, "submit-answer", 0, "发送答案", locked || !has_tickets).map(Projected)
                        .on_click(cx.listener(move |this, event, w, cx| {
                            if explicit_click(event) { this.submit(&k, activation, w, cx); }
                        }));
                    actions = actions.child(slot(button));
                }
                let k = key.clone();
                let cancel = buttons.button(&key, activation, "cancel-answer", 0, "取消提问", locked || !has_tickets).map(Projected)
                    .on_click(cx.listener(move |this, event, w, cx| {
                        if explicit_click(event) { this.dispatch(&k, activation, json!({"cancelled":true}), w, cx); }
                    }));
                view = view.child(actions.child(slot(cancel)));
                view = view.child(div().px_3().text_size(px(15.)).line_height(px(22.)).text_color(rgb(c.muted)).child("答案将进入模型上下文及会话历史。请勿提供密码或密钥；回答后仍沿工具权限检查。"));
            }
            panel = panel.child(view);
        }
        if buttons.animating { window.request_animation_frame(); }
        panel
    }
}
