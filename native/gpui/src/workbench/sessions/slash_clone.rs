//! /clone drawer: confirm the current source, copy, then offer an explicit open.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloneChoice { Confirm, Open, Dismiss }

pub(super) struct SlashClone {
    token: u64,
    pub(super) scope: BusinessScope,
    pub(super) phase: ClonePhase,
}

pub(super) enum ClonePhase {
    Reading, Confirm, Copying, Created { receipt: SessionOperationReceipt, opening: bool, blocked: bool },
    Notice(String),
}

impl RustSessionsPanel {
    pub(crate) fn clone_present(&self) -> bool {
        self.slash_clone.as_ref().is_some_and(|clone| &clone.scope == self.state.scope())
    }
    pub(crate) fn clone_available(&self) -> bool {
        self.slash_clone.is_none() && !self.state.busy()
    }
    pub(crate) fn begin_clone(&mut self) -> Option<BusinessRequest> {
        if !self.clone_available() { return None; }
        let request = self.state.request("snapshot", json!({}))?;
        self.clone_flight = Some(request.ticket);
        self.slash_clone = Some(SlashClone { token: request.ticket, scope: self.state.scope().clone(), phase: ClonePhase::Reading });
        Some(request)
    }
    pub(crate) fn clone_controls(&self) -> Option<(String, u64, Vec<(CloneChoice, &'static str)>)> {
        let clone = self.slash_clone.as_ref().filter(|clone| &clone.scope == self.state.scope())?;
        let (label, actions) = match &clone.phase {
            ClonePhase::Reading => (String::new(), vec![(CloneChoice::Dismiss, "取消")]),
            ClonePhase::Confirm => (format!("将当前会话的活动分支复制为新会话？原会话保持不变。\n{}",
                clone.scope.target.as_ref()?.session_path.as_deref()?), vec![(CloneChoice::Confirm, "确认复制"), (CloneChoice::Dismiss, "取消")]),
            ClonePhase::Copying => (String::new(), vec![(CloneChoice::Dismiss, "关闭")]),
            ClonePhase::Notice(text) => (text.clone(), vec![(CloneChoice::Dismiss, "关闭")]),
            ClonePhase::Created { receipt, opening, blocked } => {
                let target = receipt.created_target()?;
                let mut label = format!("已创建副本\n{} · {}", target.session_id?, target.session_path?);
                if let Some(warning) = receipt.payload["warning"].as_str() { label.push('\n'); label.push_str(warning); }
                if *blocked { label.push_str("\n新会话已保留。请先处理当前输入，再点击打开。"); }
                let mut actions = Vec::new();
                if !*opening && receipt.take_candidate(&clone.scope).is_some() { actions.push((CloneChoice::Open, "打开新会话")); }
                actions.push((CloneChoice::Dismiss, "留在当前会话"));
                (label, actions)
            }
        };
        Some((label, clone.token, actions))
    }
    pub(crate) fn clone_copy(&mut self, token: u64) -> Option<BusinessRequest> {
        let clone = self.slash_clone.as_mut().filter(|clone| clone.token == token && &clone.scope == self.state.scope())?;
        if !matches!(clone.phase, ClonePhase::Confirm) { return None; }
        let request = self.state.request("copy", json!({"selectionEpoch":clone.scope.epoch,"selectionIntent":clone.scope.selection,"confirmed":true}))?;
        clone.phase = ClonePhase::Copying;
        self.clone_flight = Some(request.ticket);
        Some(request)
    }
    pub(crate) fn clone_open(&mut self, token: u64) -> Option<SessionOperationReceipt> {
        if self.state.busy() { return None; }
        let clone = self.slash_clone.as_mut().filter(|clone| clone.token == token && &clone.scope == self.state.scope())?;
        let ClonePhase::Created { receipt, opening, blocked } = &mut clone.phase else { return None; };
        if *opening || receipt.take_candidate(&clone.scope).is_none() { return None; }
        *opening = true;
        *blocked = false;
        Some(receipt.clone())
    }
    pub(crate) fn owns_clone_request(&self, request: &BusinessRequest) -> bool {
        self.clone_flight == Some(request.ticket) && self.state.can_dispatch(request)
    }
    pub(super) fn receive_clone(&mut self, reply: BusinessReply, response: &Response) {
        let Some(clone) = self.slash_clone.as_mut().filter(|clone| reply.current && &clone.scope == self.state.scope()) else { return; };
        clone.phase = if let Some(error) = reply_error(&reply, response) {
            ClonePhase::Notice(error.into())
        } else if reply.operation == "snapshot" {
            let eligible = clone.scope.target.as_ref().is_some_and(|target| {
                Snapshot::parse_for_owner(&reply.payload, &target.cwd, clone.scope.epoch).is_some_and(|s| {
                    self.snapshots.get(&(clone.scope.epoch, target.cwd.clone())).is_none_or(|old| old.revision <= s.revision)
                        && s.clone_source(target)
                })
            });
            if eligible { ClonePhase::Confirm } else { ClonePhase::Notice("当前会话不可复制；请确认已保存且后端已就绪。".into()) }
        } else if let Some(phase) = MutationPhase::read(&reply) {
            if let Some(notice) = phase.notice(&reply.payload) {
                ClonePhase::Notice(notice.into())
            } else {
                let current = reply.payload["displayCurrent"] == true
                    && reply.payload["selectionEpoch"] == clone.scope.epoch && reply.payload["selectionIntent"] == clone.scope.selection;
                let receipt = SessionOperationReceipt { payload: reply.payload, current };
                if receipt.created_target().is_some() { ClonePhase::Created { receipt, opening: false, blocked: false } }
                else { ClonePhase::Notice("创建请求已收口；未收到可核验的新会话标识。".into()) }
            }
        } else { ClonePhase::Notice(INVALID_MUTATION_RECEIPT.into()) };
    }
}
