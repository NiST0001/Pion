//! Global notification settings embedded in the Capabilities pane.
use gpui::{Context, div, prelude::*, rgb};
use serde_json::{Value, json};
use std::{cell::Cell, rc::Rc};

use super::{CapabilitiesPanel, panel_style};
use crate::{agent_wire::Response, business_wire::{BusinessPanelState, BusinessRequest, BusinessScope, PanelReadQueue}, theme::NativePalette};

struct Snapshot {
    enabled: bool,
    configured: bool,
    _pending: u64,
    close_unknown: bool,
    delivery: Option<&'static str>,
}
impl Snapshot {
    fn parse(value: &Value) -> Option<Self> {
        let pending = value["pending"].as_u64().filter(|n| *n <= 9_007_199_254_740_991)?;
        let configured = value["available"].as_bool()?;
        let close_unknown = value["closeUnknown"].as_bool()?;
        if value["activation"] != "unavailable" || (close_unknown && (!configured || pending == 0)) { return None; }
        Some(Self {
            enabled: value["completionEnabled"].as_bool()?, configured, _pending: pending, close_unknown,
            delivery: match value["lastDelivery"].as_str()? {
                "none" => None,
                "submitted" => Some("最近已提交给 helper · 系统展示未确认"),
                "failed" => Some("最近一次投递失败"),
                _ => return None,
            },
        })
    }
}

pub(super) struct NotificationSettings {
    wire: BusinessPanelState,
    reads: PanelReadQueue,
    request: Option<(BusinessRequest, Option<bool>)>,
    data: Option<Snapshot>,
    error: Option<&'static str>,
    stamp: Rc<()>,
}
impl NotificationSettings {
    pub(super) fn new(tickets: Rc<Cell<u64>>) -> Self {
        Self { wire: BusinessPanelState::new("notifications", tickets), reads: PanelReadQueue::new(), request: None,
            data: None, error: None, stamp: Rc::new(()) }
    }
    pub(super) fn set_scope(&mut self, scope: &BusinessScope) {
        let scope = BusinessScope { target: None, selection: 1, epoch: scope.epoch, active: scope.active };
        if self.wire.scope() != &scope {
            if self.wire.scope().epoch != scope.epoch { self.data = None; self.error = None; self.reads.retire(); }
            self.stamp = Rc::new(());
            self.wire.set_scope(scope);
        }
    }
    pub(super) fn can_dispatch(&self, request: &BusinessRequest) -> bool { self.wire.can_dispatch(request) }
    pub(super) fn receive(&mut self, response: &Response) -> bool {
        let Some(reply) = self.wire.receive(response) else { return false; };
        let expected = self.request.take().and_then(|(_, want)| want);
        let queued = !self.reads.is_empty();
        let planned = self.reads.settled(!reply.error);
        if reply.current && (!queued || planned || reply.operation == "completion.set") {
            self.data = (!reply.error).then(|| Snapshot::parse(&reply.payload)).flatten()
                .filter(|snapshot| expected.is_none_or(|want| want == snapshot.enabled));
            self.error = self.data.is_none().then_some("通知设置未获确认，请重试");
            if self.error.is_some() { self.reads.retire(); }
        }
        true
    }
    pub(super) fn rejected(&mut self, ticket: u64) -> bool {
        if !self.request.as_ref().is_some_and(|(request, _)| request.ticket == ticket) { return false; }
        let (request, want) = self.request.take().unwrap();
        let queued = !self.reads.is_empty();
        let planned = self.reads.settled(false);
        if self.wire.can_dispatch(&request) && (!queued || planned || want.is_some()) { self.error = Some("通知设置请求未进入传输"); }
        self.wire.rejected(ticket);
        true
    }
    pub(super) fn owner_closed(&mut self, epoch: u64) {
        self.wire.owner_closed(epoch);
        if !self.wire.busy() { self.request = None; self.reads.settled(false); }
        if self.wire.scope().epoch == epoch {
            self.set_scope(&BusinessScope { active: false, ..self.wire.scope().clone() });
        }
    }
    pub(super) fn refresh(&mut self, cx: &mut Context<CapabilitiesPanel>) {
        self.reads.restart([("settings", json!({}))]);
        self.pump(cx);
    }
    pub(super) fn pump(&mut self, cx: &mut Context<CapabilitiesPanel>) {
        if let Some(request) = self.reads.next(&mut self.wire) {
            self.request = Some((request.clone(), None));
            cx.emit(request); cx.notify();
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
    pub(super) fn section(&self, palette: NativePalette, window: &mut gpui::Window, cx: &mut Context<CapabilitiesPanel>) -> gpui::Div {
        let colors = palette.colors();
        let generation = Rc::as_ptr(&self.stamp) as usize as u64;
        let mut section = panel_style::settings_card("桌面提醒", "", palette, cx);
        if let Some(error) = self.error {
            section = section.child(div().text_color(rgb(colors.warm)).child(error))
                .child(panel_style::action("notifications-retry", "重试", !self.wire.busy(), generation, palette, window, cx)
                    .on_click(cx.listener(|pane, _, _, cx| pane.notifications.refresh(cx))));
        }
        if let Some(data) = &self.data {
            let stamp = self.stamp.clone();
            let enabled = data.enabled;
            let toggle = panel_style::action("notifications-completion", if enabled { "关闭通知" } else { "开启通知" },
                !self.wire.busy(), generation, palette, window, cx)
                .on_click(cx.listener(move |pane, _, _, cx| {
                    if Rc::ptr_eq(&stamp, &pane.notifications.stamp)
                        && let Some(request) = pane.notifications.submit(Some(!enabled)) {
                        cx.emit(request); cx.notify();
                    }
                }));
            section = section.child(panel_style::settings_row("会话完成通知", if enabled { "已开启" } else { "已关闭" }, palette).child(toggle))
                .child(panel_style::settings_row("系统投递", if data.configured { "已配置通知程序 · 权限提醒已开启 · 暂无点击唤回" }
                    else { "未配置通知程序或当前平台暂未支持" }, palette));
            if let Some(delivery) = data.delivery { section = section.child(panel_style::settings_hint(&format!("上次投递：{delivery}"), palette)); }
            if data.close_unknown { section = section.child("通知程序退出状态未知，已暂停新投递，退出时仍会等待原请求。"); }
        }
        section = section.child(panel_style::settings_hint("通知和回复摘要可能在锁屏或系统通知中心显示敏感信息。", palette));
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
        let data = pane.data.as_ref().unwrap();
        assert!(data.close_unknown);
        assert_eq!(data.delivery, None);
        assert_eq!(pane.submit(Some(true)).unwrap().params["args"], json!({"enabled":true}));
    }
}
