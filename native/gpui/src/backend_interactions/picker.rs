//! Model search, thinking level handoff and the shared drawer's lifetime.
use super::*;

pub(super) fn model_row_key(id: &str, opening: Option<ModelSearch>, action: ModelAction) -> String {
    // Display indices are append-only for this opening, even when a snapshot
    // removes or reselects a row. The request token is for dispatch only.
    let opening = opening.map_or(0, |search| search.opening);
    match action {
        ModelAction::Choose(index) | ModelAction::Current(index) => format!("{id}-{opening}-{index}"),
        _ => format!("{id}-{opening}"),
    }
}

impl InteractionPanel {
    pub(crate) fn set_model_search(&mut self, route: &str, search: Option<ModelSearch>, cx: &mut Context<Self>) {
        if self.model_search(route) != search || (search.is_none() && self.model_search.is_some()) {
            let switch = self.model_search(route).zip(search).is_some_and(|(old, new)| old.kind != new.kind);
            self.picker_presentation.change_page(search.filter(|_| switch).map(|page| page.kind));
            self.retire_command_drawer();
            self.model_search = search.map(|search| (SharedString::from(route.to_owned()), search));
            if !switch { self.model_query.clear(); }
            cx.notify();
        }
    }

    pub(crate) fn model_search(&self, route: &str) -> Option<ModelSearch> {
        self.model_search.as_ref().filter(|(owner, _)| owner.as_str() == route).map(|(_, search)| *search)
    }

    pub(crate) fn model_query(&self, search: ModelSearch) -> &str {
        if search.kind == ModelSearchKind::Model && self.model_search.as_ref().is_some_and(|(_, active)| *active == search) {
            &self.model_query
        } else { "" }
    }

    pub(crate) fn set_model_query(&mut self, search: ModelSearch, query: &str, cx: &mut Context<Self>) {
        if self.model_search.as_ref().is_some_and(|(_, active)| *active == search) {
            let query = query.trim().to_lowercase();
            if query != self.model_query {
                self.picker_presentation.reset_results();
                self.model_query = query;
                self.retain_picker_press();
                cx.notify();
            }
        }
    }

    /// Publish together with the controls for this exact workspace selection.
    pub(crate) fn set_thinking_scale(&mut self, scale: Option<ThinkingScale>, cx: &mut Context<Self>) {
        let changed = self.thinking_scale != scale;
        let slider_changed = if let Some(scale) = &scale {
            self.thinking_slider.as_mut().is_some_and(|slider| slider.publish(scale, self.started.elapsed().as_secs_f64()))
        } else {
            self.thinking_slider.take().is_some()
        };
        if changed {
            self.picker_presentation.invalidate_copy();
            self.thinking_scale = scale;
        }
        if changed || slider_changed { cx.notify(); }
    }

    pub(super) fn emit_thinking_slider(&mut self, origin: thinking_slider::Origin, position: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(controls) = &self.controls else { return; };
        let revision = controls.revision;
        let activation = Activation { scope_generation: self.model.scope_generation,
            incarnation: revision, input_generation: self.input_generation };
        if !self.accepts_input(activation, window) || cx.has_active_drag() || window.has_active_prompt()
            || gpui_base::active_focus_trap(window, cx).is_some() || self.question_composing(window, cx) { return; }
        let Some(slider) = self.thinking_slider.as_mut().filter(|slider| slider.accepts_origin(origin)) else { return; };
        let Some((action, choice)) = slider.stage_choice(position) else { return; };
        let request = WorkspaceRequest { revision, action };
        cx.notify();
        let panel = cx.weak_entity();
        // Recheck retired input at delivery, never handle or reset a gesture here.
        window.defer(cx, move |window, cx| {
            let _ = panel.update(cx, |panel, cx| {
                let eligible = panel.accepts_input(activation, window) && panel.model.scope_generation == activation.scope_generation
                    && panel.controls.as_ref().is_some_and(|controls| controls.revision == request.revision
                        && panel.thinking_scale.as_ref().is_some_and(|scale| controls.thinking_choices_enabled(scale)))
                    && !cx.has_active_drag() && !window.has_active_prompt()
                    && gpui_base::active_focus_trap(window, cx).is_none() && !panel.question_composing(window, cx);
                let Some(slider) = &mut panel.thinking_slider else { return; };
                if eligible && slider.accepts_origin(origin) {
                    // Root still owns drawer visibility and the Composer IME check.
                    cx.emit(request);
                    // Let this action reach the subscriber before a later host
                    // publication takes over its displayed choice.
                    cx.defer(move |_| choice.set(true));
                } else if slider.discard_choice(&choice) {
                    cx.notify();
                }
            });
        });
    }

    pub(crate) fn bind_picker_scroll(&mut self, scroll: crate::controls::SmoothScrollHandle) {
        self.picker_presentation.attach_scroll(scroll);
    }

    pub(crate) fn advance_drawer(&mut self, page: Option<DrawerPage>, interactive: bool, now: f64, immediate: bool) -> (bool, bool) {
        self.picker_presentation.advance(page, interactive, now, immediate || self.forced_colors)
    }

    pub(crate) fn suspend_picker(&mut self) {
        self.picker_presentation.suspend();
        self.pause_picker_input();
    }

    pub(crate) fn pause_picker_input(&mut self) {
        self.picker_presentation.retire_scroll();
        self.retire_command_projection();
        if let Some(slider) = &mut self.thinking_slider { slider.invalidate(); }
    }

    pub(super) fn retire_command_drawer(&mut self) {
        self.picker_presentation.retire_scroll();
        self.retire_command_projection();
        self.model_row_focus.clear();
        self.thinking_slider = None;
    }

    /// Explicit fold notification: the displayed opening supplies the exact
    /// selection and token, before the Composer retires its input surface.
    pub(crate) fn emit_picker_close(&self, route: &str, cx: &mut Context<Self>) {
        if self.model_search(route).is_none() { return; }
        let Some(controls) = &self.controls else { return; };
        if let Some((action, _)) = controls.command_actions().find(|(action, _)| matches!(action, WorkspaceAction::Model(_, ModelAction::Close))) {
            cx.emit(WorkspaceRequest { revision: controls.revision, action: *action });
        }
    }
}
