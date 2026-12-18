//! Model picker scheduling and the independent Chat backend identity fence.
use super::{Selection, Workspace};
use crate::backend_models::ModelRuntimeStatus;

impl Workspace {
    pub(super) fn observed_model_backend(&self, selection: &Selection) -> Option<&str> {
        if self.chat.selection() != Some(selection) { return None; }
        if selection.target.session_path.is_some() {
            return self.chat.slash_mode_backend().map(|(backend, _)| backend);
        }
        if self.chat.prepared_target() != Some(&selection.target) { return None; }
        self.chat.prepared_backend_id()
    }

    pub(super) fn model_runtime_status(&self, selection: &Selection) -> Option<&ModelRuntimeStatus> {
        self.models.runtime_status(selection, self.observed_model_backend(selection))
    }

    pub(super) fn can_choose_thinking(&self, selection: &Selection) -> bool {
        if let Some(status) = self.model_runtime_status(selection) {
            return status.can_choose_thinking;
        }
        // With no runtime the picker may show its static page, without a slider.
        self.observed_model_backend(selection).is_none()
            || self.chat.status_thinking().is_none() || self.chat.status_can_think()
    }

    pub(super) fn observe_model_visibility(&mut self, visible: bool) {
        // Temporary input overlays and focus loss leave the picker visible.
        if !visible && self.model_scope.is_some() {
            self.models.close_picker();
            self.model_scope = None;
            self.model_command = None;
            self.dirty = true;
        }
    }

    pub(super) fn observe_models(&mut self) -> bool {
        let current = self.model_selection().cloned();
        let backend = current.as_ref().and_then(|s| self.observed_model_backend(s)).map(str::to_owned);
        self.models.observe_runtime(current.as_ref(), backend.as_deref())
    }

    pub(super) fn advance_models(&mut self, visible: bool, exact_input: bool) -> bool {
        let mut changed = self.observe_models();
        let can_read = visible && self.model_selection().is_some();
        let writable = self.model_action_selection().filter(|s| visible && self.model_scope.as_ref() == Some(s)).cloned();
        changed |= self.models.advance(can_read, writable.is_some());
        if exact_input && let Some(selection) = writable
            && let Some((token, action)) = self.models.take_exact_parameter_action(&selection)
        {
            // The picker owns dispatch/receipt errors.
            let _ = self.models.act(&selection, token, action);
            changed = true;
        }
        changed
    }
}
