//! Composer-only lease for `/clone`. Copy still uses the Sessions business lane;
//! opening a created copy uses the separate workbench destination transaction.
use super::{App, DraftReceipt, Entity, MainView, Window, Workspace, WorkspaceAction, WorkspaceRequest, desktop_command_name};
use crate::{business_workbench::Destination, p4_sessions::CloneChoice};
use pion_native_dev::business_wire::BusinessScope;

pub(super) struct DrawerLease { scope: BusinessScope, generation: u64 }

fn has_clone_argument(text: &str) -> bool {
    // Same whitespace as the shared desktop slash parser.
    let space = |c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace());
    text.trim_matches(space).contains(space)
}

impl Workspace {
    /// None is another verb; Some(false) consumes clone without navigation or IO.
    pub(crate) fn clone_slash(&mut self, route: &str, draft: &DraftReceipt, content: &Entity<MainView>,
        window: &mut Window, cx: &mut App,
    ) -> Option<bool> {
        if desktop_command_name(&draft.text) != Some("clone") { return None; }
        if !window.is_visible() || !window.is_window_active() { return Some(false); }
        let Some(source) = self.media_context(content, window, cx)
            .filter(|source| source.selection.route == route && source.draft == *draft) else { return Some(false); };
        let scope = self.workbench_scope(true);
        if !scope.active || self.workbench().is_none() || scope.selection != source.selection.revision
            || scope.target.as_ref() != Some(&source.selection.target) { return Some(false); }
        let target = &source.selection.target;
        let notice = if has_clone_argument(&draft.text) {
            Some("用法：/clone（无需参数）。草稿已保留。")
        } else if !draft.attachment_ids.is_empty() || !draft.reference_ids.is_empty() {
            Some("此命令无需附件或引用，草稿已保留。")
        } else if target.session_path.is_none() || target.session_id.is_none() {
            Some("当前会话尚未持久化，草稿已保留。")
        } else if self.clone_source_busy(cx) {
            Some("请等待当前操作收口并处理排队消息，草稿已保留。")
        } else if self.clone_drawer_current(cx) || self.workbench().is_none_or(|view| !view.read(cx).clone_available(cx)) {
            Some("当前有会话操作，或复制暂不可用；草稿已保留。")
        } else { None };
        self.command_notice = notice.map(str::to_owned);
        self.dirty = true;
        if notice.is_some() { return Some(false); }
        let Some(view) = self.workbench().cloned() else { return Some(false); };
        if !content.update(cx, |view, cx| view.open_command_drawer(route, cx)) { return Some(false); }
        let generation = self.panel.read(cx).clone_drawer_generation();
        if generation == u64::MAX { return Some(false); }
        self.clone_drawer = Some(DrawerLease { scope, generation });
        self.set_workbench_destination(Some(Destination::Clone), cx);
        self.sync_workbench(true, cx);
        let Some(request) = view.update(cx, |view, cx| view.begin_clone(cx)) else {
            self.retire_clone_drawer(cx);
            return Some(false);
        };
        self.workbench_request(&request, true, cx);
        content.update(cx, |view, cx| view.clear_backend_command(route, draft, window, cx));
        Some(true)
    }

    fn clone_source_busy(&self, cx: &App) -> bool {
        self.slash_modes.busy() || self.commands.pending() || self.models.pending() || self.chat.mutation_pending()
            || self.chat.busy() || self.chat.send_unknown() || self.chat.stop_unknown() || self.chat.resume_unknown()
            || self.chat.queue_lines().is_some_and(|queue| !queue.is_empty()) || self.panel.read(cx).resolution_pending()
            || self.media.is_busy() || self.reference_preparing() || self.removed.is_some()
            || self.rewind_pending() || self.workbench_destination_pending()
    }

    pub(crate) fn clone_drawer_current(&self, cx: &App) -> bool {
        self.clone_drawer.as_ref().is_some_and(|lease| {
            lease.generation == self.panel.read(cx).clone_drawer_generation()
                && self.workbench_scope_matches(Some(&lease.scope), true)
                && self.workbench().is_some_and(|view| view.read(cx).clone_present(cx))
        })
    }

    pub(crate) fn retire_clone_drawer(&mut self, cx: &mut App) {
        if self.clone_drawer.take().is_none() { return; }
        self.set_workbench_destination(None, cx);
        self.dirty = true;
    }

    pub(super) fn project_clone_drawer(&self, actions: &mut Vec<(WorkspaceAction, gpui::SharedString)>, cx: &App) -> Option<gpui::SharedString> {
        if !self.clone_drawer_current(cx) { return None; }
        let (label, token, choices) = self.workbench()?.read(cx).clone_controls(cx)?;
        actions.extend(choices.into_iter().map(|(choice, label)| (WorkspaceAction::CloneSession(token, choice), label.into())));
        Some(label.into())
    }

    pub(crate) fn clone_drawer_action(&mut self, event: &WorkspaceRequest, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        let WorkspaceAction::CloneSession(token, choice) = event.action else { return; };
        if event.revision != self.chat.selection_revision() || !self.clone_drawer_current(cx) { return; }
        let Some(view) = self.workbench().cloned() else { return; };
        if !view.read(cx).clone_controls(cx).is_some_and(|(_, current, choices)| {
            current == token && choices.iter().any(|(action, _)| *action == choice)
        }) { return; }
        match choice {
            CloneChoice::Dismiss => self.retire_clone_drawer(cx),
            CloneChoice::Confirm if !self.clone_source_busy(cx) => {
                if let Some(request) = view.update(cx, |view, cx| view.clone_copy(token, cx)) {
                    self.workbench_request(&request, true, cx);
                }
            }
            CloneChoice::Confirm => self.workbench_notice("请等待当前操作收口并处理排队消息，再确认复制。"),
            CloneChoice::Open => {
                let Some(receipt) = view.update(cx, |view, cx| view.clone_open(token, cx)) else { return; };
                let scope = view.read(cx).scope().clone();
                let generation = view.read(cx).navigation_revision();
                if !self.open_workbench_effect(&receipt, &scope, generation, true, content, window, cx) {
                    view.update(cx, |view, cx| view.open_not_admitted(&receipt, cx));
                }
            }
        }
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clone_arguments_stay_local() {
        for raw in ["/clone", "\u{feff}/CLONE \t\n"] {
            assert_eq!(desktop_command_name(raw), Some("clone"));
            assert!(!has_clone_argument(raw));
        }
        for raw in ["/clone other", "/clone\nother"] {
            assert_eq!(desktop_command_name(raw), Some("clone"));
            assert!(has_clone_argument(raw));
        }
    }
}
