//! Model-only view of a verified pre-Send runtime. The wire scope stays on the
//! logical draft selection; runtime identity only fences the model projection.
use super::{App, Selection, Workspace};
use crate::backend_models::PreparedModelStatus;

impl Workspace {
    pub(super) fn model_read_selection(&self, cx: &App) -> Option<&Selection> {
        self.model_read_context_selection(cx).filter(|_| !self.models.pending())
    }

    pub(super) fn model_read_context_selection(&self, cx: &App) -> Option<&Selection> {
        self.model_selection().filter(|_| self.model_controls_context_idle(cx)
            && (!self.chat.mutation_pending() || self.chat.draft_start_pending() || self.chat.resume_pending()))
    }

    pub(super) fn prepared_model_backend(&self, selection: &Selection) -> Option<&str> {
        if self.chat.selection() != Some(selection) { return None; }
        if selection.target.session_path.is_some() {
            return self.chat.slash_mode_backend().map(|(backend, _)| backend);
        }
        if self.chat.prepared_target() != Some(&selection.target) { return None; }
        self.chat.prepared_backend_id()
    }

    pub(super) fn prepared_model_status(&self, selection: &Selection) -> Option<&PreparedModelStatus> {
        self.models.prepared_status(selection, self.prepared_model_backend(selection)?)
    }

    pub(super) fn can_choose_thinking(&self, selection: &Selection) -> bool {
        // A cold explicit click prepares the runtime before reading supported levels.
        if self.prepared_model_backend(selection).is_none() { return true; }
        if selection.target.session_path.is_none() {
            self.prepared_model_status(selection).is_some_and(PreparedModelStatus::can_choose_thinking)
        } else {
            self.chat.status_can_think()
        }
    }

    pub(super) fn observe_prepared_models(&mut self, visible: bool) -> bool {
        let current = self.model_selection().filter(|_| visible).cloned();
        let backend = current.as_ref().and_then(|selection| self.prepared_model_backend(selection)).map(str::to_owned);
        self.models.observe_prepared(current.as_ref(), backend.as_deref())
    }

    pub(super) fn advance_prepared_models(&mut self, visible: bool, cx: &App) -> bool {
        let current = self.model_selection().filter(|_| visible).cloned();
        let backend = current.as_ref().and_then(|selection| self.prepared_model_backend(selection)).map(str::to_owned);
        let admitted = visible && self.model_action_selection(cx).is_some()
            && !self.chat.model_runtime_pending() && self.chat.model_runtime_failure().is_none()
            && !self.slash_modes.busy() && !self.workbench_preclose_pending()
            && !self.rewind_holds_selection() && self.removed.is_none();
        let mut changed = self.models.sync_prepared(current.as_ref(), backend.as_deref(), admitted);
        if self.model_scope.as_ref() == current.as_ref()
            && let Some(selection) = current.as_ref()
            && let Some(error) = self.chat.model_runtime_failure() {
            changed |= self.models.runtime_failed(selection, error);
            if self.command_notice.as_deref() != Some(error) {
                self.command_notice = Some(error.to_owned());
                changed = true;
            }
        }
        if admitted && self.model_scope.as_ref() == current.as_ref()
            && let (Some(selection), Some(backend)) = (current.as_ref(), backend.as_deref())
            && let Some((token, action)) = self.models.take_exact_parameter_action(selection, backend)
        {
            if let Err(error) = self.models.act(selection, token, action) {
                self.command_notice = Some(error.to_owned());
            }
            changed = true;
        }
        if changed { self.sync_selection_hold(); }
        changed
    }
}
