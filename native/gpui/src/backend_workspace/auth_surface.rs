//! Project login controls and challenges independently of the global auth operation.
use super::{
    AgentMode, App, Entity, InteractionPanel, OwnerState, TextChallenge, Window, Workspace,
    WorkspaceAction, WorkspaceRequest,
};
use crate::{backend_auth::AuthAction, backend_interactions::WorkspaceControls};

impl Workspace {
    pub(crate) fn auth_panel(&self) -> &Entity<InteractionPanel> { &self.auth_panel }

    pub(super) fn auth_ready(&self) -> bool {
        let owner = self.owner.borrow();
        owner.state() == OwnerState::Ready && owner.mode() == AgentMode::Interactive
            && owner.connection_epoch() == self.chat.epoch()
    }

    /// Retire only the UI admission. The global adapter still pumps the same
    /// owner and operation even when this surface is absent.
    pub fn set_auth_surface(&mut self, visible: bool, cx: &mut App) -> bool {
        if self.auth_surface == visible { return false; }
        self.auth_surface = visible;
        self.retire_auth_display(cx);
        true
    }

    pub fn retire_auth_display(&mut self, cx: &mut App) {
        self.auth_revision = self.auth_revision.saturating_add(1);
        self.displayed_auth_text = None;
        self.auth.conceal_device_code();
        self.auth_panel.update(cx, |view, cx| {
            view.clear_auth_text(cx);
            view.set_auth_device_code(None, cx);
            view.set_controls(None, cx);
        });
        self.dirty = true;
    }

    pub(super) fn sync_auth_device_code(&self, cx: &mut App) {
        let code = if self.auth_surface && self.auth_revision != u64::MAX && self.auth_ready() {
            self.auth.revealed_device_code()
        } else { None };
        self.auth_panel.update(cx, |view, cx| view.set_auth_device_code(code, cx));
    }

    fn current_auth_text(&self) -> Option<TextChallenge> {
        if !self.auth_surface || self.auth_revision == u64::MAX || !self.auth.visible() || !self.auth_ready() {
            return None;
        }
        self.auth.text_challenge()
    }

    pub(super) fn recheck_auth_text(&mut self, cx: &mut App) -> bool {
        if self.displayed_auth_text.is_some() && self.displayed_auth_text != self.current_auth_text() {
            self.retire_auth_display(cx);
            return true;
        }
        false
    }

    pub(super) fn auth_action(&mut self, request: &WorkspaceRequest, window: &mut Window, cx: &mut App) {
        if !self.auth_surface || !window.is_visible() || !window.is_window_active()
            || self.auth_revision == u64::MAX || request.revision != self.auth_revision { return; }
        self.auth_notice = match request.action {
            WorkspaceAction::OpenAuth if !self.auth.visible() && self.auth_ready() => {
                self.retire_auth_display(cx);
                self.auth.open().err().map(|_| "暂时无法打开提供商登录管理。")
            }
            WorkspaceAction::CloseAuth if self.auth.visible() => {
                self.clear_auth_provider_hint();
                self.retire_auth_display(cx);
                self.auth.hide();
                None
            }
            WorkspaceAction::SubmitAuthText => {
                let Some(challenge) = self.current_auth_text() else { return; };
                if self.displayed_auth_text.as_ref() != Some(&challenge) { return; }
                // The panel checks its own IME state and gives up the value
                // synchronously; no event or workspace state carries the text.
                let Some(value) = self.auth_panel.update(cx, |view, cx| view.take_auth_text(&challenge, window, cx)) else { return; };
                self.retire_auth_display(cx);
                self.auth.submit_text(&challenge, value).err().map(|_| "登录管理操作未能执行，请核对当前状态。")
            }
            WorkspaceAction::Auth(token, action) if action != AuthAction::Close && self.auth.visible() && self.auth_ready()
                && self.auth.controls().is_some_and(|(_, controls)| controls.iter().any(|(t, a, _)| (*t, *a) == (token, action))) => {
                let result = self.auth.act(token, action);
                self.sync_auth_device_code(cx);
                self.recheck_auth_text(cx);
                result.err().map(|_| "登录管理操作未能执行，请核对当前状态。")
            }
            _ => return,
        };
        self.dirty = true;
    }

    pub(crate) fn project_auth(&mut self, cx: &mut App) {
        let mut actions = Vec::new();
        let mut auth_label = None;
        let auth_text = self.current_auth_text();
        if self.auth_surface && self.auth_revision != u64::MAX {
            let ready = self.auth_ready();
            if self.auth.visible() {
                actions.push((WorkspaceAction::CloseAuth, "关闭登录管理".into()));
                let mut status = if !ready {
                    "提供商登录管理 · 本地业务后端已断开".to_owned()
                } else if let Some((status, options)) = self.auth.controls() {
                    actions.extend(options.into_iter().filter(|(_, action, _)| *action != AuthAction::Close)
                        .map(|(token, action, label)| (WorkspaceAction::Auth(token, action), label.into())));
                    status
                } else {
                    "提供商登录管理 · 状态暂不可用".to_owned()
                };
                if let Some(provider) = self.auth_provider_hint() {
                    status.push_str("\n所请求的提供商：");
                    status.push_str(provider);
                }
                if let Some(notice) = self.auth_notice {
                    status.push('\n');
                    status.push_str(notice);
                }
                auth_label = Some(status.into());
            } else if ready {
                actions.push((WorkspaceAction::OpenAuth, "提供商登录管理".into()));
                auth_label = self.auth_notice.map(Into::into);
            }
        }
        self.displayed_auth_text = auth_text.clone();
        let controls = (!actions.is_empty() || auth_label.is_some()).then_some(WorkspaceControls {
            revision: 0,
            auth_revision: self.auth_revision,
            history_pending: false,
            model_label: None,
            model_actions_enabled: false,
            model_choices_enabled: false,
            resume_label: None,
            auth_label,
            auth_text,
            queue_detail: None,
            actions,
        });
        self.auth_panel.update(cx, |view, cx| view.set_controls(controls, cx));
    }
}
