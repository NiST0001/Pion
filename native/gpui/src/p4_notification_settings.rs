//! Global notification settings embedded in the Capabilities pane.
use gpui::{Context, div, prelude::*, rgb};
use serde_json::{Value, json};
use std::{cell::Cell, rc::Rc};

use super::{CapabilitiesPanel, controls};
use crate::{agent_wire::Response, business_wire::{BusinessPanelState, BusinessRequest, BusinessScope}, theme::NativePalette};

struct Snapshot {
    enabled: bool,
    configured: bool,
    pending: u64,
    close_unknown: bool,
    delivery: &'static str,
}
impl Snapshot {
    fn parse(value: &Value) -> Option<Self> {
        let pending = value["pending"].as_u64().filter(|n| *n <= 9_007_199_254_740_991)?;
        let configured = value["available"].as_bool()?;
        let close_unknown = value["closeUnknown"].as_bool()?;
        if value["activation"] != "unavailable" || (close_unknown && (!configured || pending == 0)) { return None; }
        Some(Self {
            enabled: value["completionEnabled"].as_bool()?, configured, pending, close_unknown,
            delivery: match value["lastDelivery"].as_str()? {
                "none" => "本次启动尚无已收口投递",
                "submitted" => "最近已提交给 helper · 系统展示未确认",
                "failed" => "最近一次投递失败",
                _ => return None,
            },
        })
    }
}

pub(super) struct NotificationSettings {
    wire: BusinessPanelState,
    request: Option<(BusinessRequest, Option<bool>)>,
    data: Option<Snapshot>,
    error: Option<&'static str>,
    stamp: Rc<()>,
}
impl NotificationSettings {
    pub(super) fn new(tickets: Rc<Cell<u64>>) -> Self {
        Self { wire: BusinessPanelState::new("notifications", tickets), request: None,
            data: None, error: None, stamp: Rc::new(()) }
    }
    pub(super) fn set_scope(&mut self, scope: &BusinessScope) {
        let scope = BusinessScope { target: None, selection: 1, epoch: scope.epoch, active: scope.active };
        if self.wire.scope() != &scope {
            self.data = None;
            self.error = None;
            self.stamp = Rc::new(());
            self.wire.set_scope(scope);
        }
    }
    pub(super) fn can_dispatch(&self, request: &BusinessRequest) -> bool { self.wire.can_dispatch(request) }
    pub(super) fn receive(&mut self, response: &Response) -> bool {
        let Some(reply) = self.wire.receive(response) else { return false; };
        let expected = self.request.take().and_then(|(_, want)| want);
        if reply.current {
            self.data = (!reply.error).then(|| Snapshot::parse(&reply.payload)).flatten()
                .filter(|snapshot| expected.is_none_or(|want| want == snapshot.enabled));
            self.error = self.data.is_none().then_some("通知设置未获确认，请重新读取");
        }
        true
    }
    pub(super) fn rejected(&mut self, ticket: u64) -> bool {
        if !self.request.as_ref().is_some_and(|(request, _)| request.ticket == ticket) { return false; }
        let (request, _) = self.request.take().unwrap();
        if self.wire.can_dispatch(&request) { self.error = Some("通知设置请求未进入传输"); }
        self.wire.rejected(ticket);
        true
    }
    pub(super) fn owner_closed(&mut self, epoch: u64) {
        self.wire.owner_closed(epoch);
        if !self.wire.busy() { self.request = None; }
        if self.wire.scope().epoch == epoch {
            self.set_scope(&BusinessScope { active: false, ..self.wire.scope().clone() });
        }
    }
    fn submit(&mut self, want: Option<bool>) -> Option<BusinessRequest> {
        if want.is_some_and(|want| self.data.as_ref().is_none_or(|data| data.enabled == want)) { return None; }
        let (operation, args) = want.map_or_else(|| ("settings", json!({})), |want| ("completion.set", json!({"enabled": want})));
        let request = self.wire.request(operation, args)?;
        self.stamp = Rc::new(());
        self.error = None;
        self.request = Some((request.clone(), want));
        Some(request)
    }
    pub(super) fn section(&self, palette: NativePalette, cx: &mut Context<CapabilitiesPanel>) -> impl IntoElement {
        let colors = palette.colors();
        let action = |id, label, want, cx: &mut Context<CapabilitiesPanel>| {
            let stamp = self.stamp.clone();
            controls::button(id, label, palette).disabled(self.wire.busy())
                .on_click(cx.listener(move |pane, _, _, cx| {
                    if Rc::ptr_eq(&stamp, &pane.notifications.stamp) {
                        if let Some(request) = pane.notifications.submit(want) {
                            cx.emit(request); cx.notify();
                        }
                    }
                }))
        };
        let mut section = div().flex().flex_col().gap_2().pb_2()
            .when(palette == NativePalette::Contrast, |d| d.border_b_1().border_color(rgb(colors.border)))
            .child("系统通知")
            .child("权限提醒由启动时显式配置的 Linux 通知 helper 启用，需回 Pion 手动确认。通知和回复摘要可能在锁屏或系统通知中心显示敏感信息。")
            .child(action("notifications-refresh", "读取通知设置与状态", None, cx));
        if let Some(error) = self.error { section = section.child(div().text_color(rgb(colors.warm)).child(error)); }
        if self.wire.busy() { section = section.child("等待通知设置请求收口…"); }
        if let Some(data) = &self.data {
            section = section
                .child(if data.configured { "已显式配置 helper · 权限提醒启用 · 点击唤回不可用" } else { "通知投递不可用 · 未配置 helper 或平台不受支持" })
                .child(if data.enabled { "会话完成通知偏好：开启" } else { "会话完成通知偏好：关闭" })
                .child(action("notifications-completion", if data.enabled { "关闭会话完成通知" } else { "开启会话完成通知" }, Some(!data.enabled), cx))
                .child(format!("上次读取的投递状态：{}", data.delivery));
            if data.pending > 0 { section = section.child(format!("等待 helper 收口：{}", data.pending)); }
            if data.close_unknown { section = section.child("helper 收口未知 · 新投递暂停，退出仍等待原请求"); }
        } else { section = section.child("会话完成通知偏好：待读取"); }
        section
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_wire::AgentMethod;

    #[test]
    fn global_setting_waits_for_receipt_and_retires_hidden_publication() {
        let mut pane = NotificationSettings::new(Rc::new(Cell::new(0)));
        let mut scope = BusinessScope { target: None, selection: 0, epoch: 3, active: true };
        pane.set_scope(&scope);
        assert!(pane.submit(Some(true)).is_none());
        let request = pane.submit(None).unwrap();
        assert_eq!(request.params["target"], Value::Null);
        assert!(pane.can_dispatch(&request));
        scope.active = false; pane.set_scope(&scope);
        scope.active = true; pane.set_scope(&scope);
        assert!(!pane.can_dispatch(&request));
        assert!(pane.submit(None).is_none());
        let mut value = request.params.clone();
        value["payload"] = json!({"completionEnabled":false,"available":true,"pending":1,
            "closeUnknown":true,"activation":"unavailable","lastDelivery":"none"});
        let mut response = Response { ticket: request.ticket, connection_epoch: 3, id: 1,
            method: AgentMethod::BusinessRequest, result: Ok(value.clone()) };
        assert!(pane.receive(&response));
        assert!(pane.data.is_none());
        let request = pane.submit(None).unwrap();
        value["intentRevision"] = request.params["intentRevision"].clone();
        response.ticket = request.ticket;
        response.result = Ok(value);
        assert!(pane.receive(&response));
        assert!(pane.data.as_ref().unwrap().close_unknown);
        assert_eq!(pane.submit(Some(true)).unwrap().params["args"], json!({"enabled":true}));
    }
}
