//! Resident command directory and explicit existing-runtime preparation. No mount I/O.
use std::{cell::Cell, rc::Rc};
use gpui::{div, prelude::*, px, rgb, Context, Entity, EntityInputHandler, EventEmitter, Focusable, Window};
use gpui_base::input::{InputBase, Textarea, TextareaState};
use serde_json::{json, Value};
use crate::{agent_wire::Response, business_wire::{BusinessPanelState, BusinessRequest, BusinessScope}, theme::{self, NativePalette}};

/// Command output is bounded plain text, independent of Markdown/history/usage.
pub fn command_notice(value: &Value) -> Option<String> {
    let status = value["status"].as_str()?;
    if !["display", "unsupported", "unavailable"].contains(&status) { return None; }
    let text = value["text"].as_str()?;
    if text.chars().count() > 16000 || text.chars().any(|c| c.is_control() && c != '\n' && c != '\t') { return None; }
    let argument = value["navigation"]["argument"].as_str().filter(|s| s.encode_utf16().count() <= 4096 && !s.chars().any(char::is_control));
    Some(match argument { Some(argument) => format!("{status} · {text}\n请求参数（保持精确值）：{argument}\n模型、级别及模式参数请在已打开页内明确选择并提交。"),
        None => format!("{status} · {text}") })
}
pub fn send_outcome(receipt: &crate::conversation_state::SendReceipt, value: &Value) -> crate::conversation_state::SendOutcome {
    use crate::conversation_state::SendOutcome;
    if value.get("command").is_some() {
        if value["target"] == receipt.target.wire(receipt.selection) { SendOutcome::NotSent } else { SendOutcome::Unknown }
    } else { receipt.outcome(value) }
}
pub fn native_command(text: &str) -> bool {
    crate::conversation_state::desktop_command(text) || text.trim().strip_prefix('/').and_then(|s| s.split_whitespace().next())
        .is_some_and(|s| ["help", "status", "credits"].contains(&s.to_ascii_lowercase().as_str()))
}
pub struct CommandsPanel {
    state: BusinessPanelState, palette: NativePalette, input: Entity<TextareaState>,
    commands: Vec<(String, String, bool)>, lease: Option<Value>, notice: String,
}
impl EventEmitter<BusinessRequest> for CommandsPanel {}
impl CommandsPanel {
    pub fn new(tickets: Rc<Cell<u64>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextareaState::new(window, cx).placeholder("/help 或核心命令及参数").auto_grow(1, 4));
        Self { state: BusinessPanelState::new("commands", tickets), palette: NativePalette::default(), input,
            commands: Vec::new(), lease: None, notice: "目录项填入命令后点击执行。导航打开既有页面；变更沿页内明确操作。准备仅查询已有 SDK。".into() }
    }
    pub fn set_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        if self.state.scope() != &scope { self.lease = None; }
        self.state.set_scope(scope); cx.notify();
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.palette = palette; cx.notify(); }
    pub fn can_dispatch(&self, request: &BusinessRequest) -> bool { self.state.can_dispatch(request) }
    fn request(&mut self, op: &str, args: Value, cx: &mut Context<Self>) {
        if let Some(request) = self.state.request(op, args) { cx.emit(request); cx.notify(); }
    }
    fn execute(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.input.update(cx, |s, cx| s.marked_text_range(window, cx).is_some()) { return; }
        let raw = self.input.read(cx).value().to_string();
        if !native_command(&raw) || raw.encode_utf16().count() > 16384 {
            self.notice = "请输入目录中的核心命令；资源命令请在聊天输入框发送。".into(); cx.notify(); return;
        }
        let mut args = json!({"rawSlash":raw});
        if let Some(scope) = &self.lease { args["scope"] = scope.clone(); }
        self.request("execute", args, cx);
    }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) {
        let Some(reply) = self.state.receive(response) else { return; };
        if reply.current {
            self.lease = None;
            if !reply.error {
                if let Some(notice) = command_notice(&reply.payload) {
                    self.notice = notice;
                    // The host rechecks the full scope against its private original lease.
                    if let Some(scope) = reply.payload.get("scope").filter(|s| s.is_object()) { self.lease = Some(scope.clone()); }
                    if let Some(entries) = reply.payload["commands"].as_array().filter(|v| v.len() <= 256) {
                        self.commands = entries.iter().filter_map(|v| {
                            let name = v["name"].as_str()?; let description = v["description"].as_str()?;
                            let availability = v["availability"].as_str()?;
                            if name.len() > 128 || description.chars().count() > 1024 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                                || !["available", "unsupported"].contains(&availability) { return None; }
                            Some((name.into(), description.into(), availability == "available"))
                        }).collect();
                    }
                } else { self.notice = "命令回执格式无效；原输入保留。".into(); }
            } else { self.notice = "命令操作失败或结果待确认；输入保留，未自动重试。".into(); }
        }
        cx.notify();
    }
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) {
        self.state.rejected(ticket); self.notice = "请求未准入；输入保留。".into(); cx.notify();
    }
    pub fn closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.state.owner_closed(epoch); self.lease = None; self.notice = "所属连接已关闭；输入保留。".into(); cx.notify();
    }
}
impl Render for CommandsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette.colors(); let disabled = !self.state.scope().active || self.state.busy();
        let mut panel = div().id("p4-commands").flex().flex_col().gap_2().text_color(rgb(c.text))
            .child("原生命令 · 目录、状态及帮助仅读；导航保留聊天和草稿；认证、模型及策略沿页内明确操作。")
            .child(div().flex().gap_2()
                .child(theme::button("commands-list", "读取目录", self.palette).disabled(disabled)
                    .on_click(cx.listener(|this, _, _, cx| this.request("list", json!({}), cx))))
                .child(theme::button("commands-prepare", "准备已有后端", self.palette).disabled(disabled)
                    .on_click(cx.listener(|this, _, _, cx| this.request("prepare", json!({}), cx)))))
            .child(InputBase::new("commands-input").w_full().p_2().border_1().border_color(rgb(c.border))
                .focused(self.input.focus_handle(cx).is_focused(window)).accessibility_label("原生命令及参数").child(Textarea::new(&self.input)))
            .child(theme::button("commands-execute", "执行", self.palette).disabled(disabled)
                .on_click(cx.listener(|this, _, window, cx| this.execute(window, cx))))
            .child(div().id("commands-notice").max_h(px(260.)).overflow_y_scroll().child(self.notice.clone()));
        for (index, (name, description, available)) in self.commands.iter().enumerate() {
            let raw = format!("/{name}");
            panel = panel.child(theme::button(("command-entry", index), format!("/{name} · {description} · {}", if *available { "available" } else { "unsupported" }), self.palette)
                .disabled(disabled).on_click(cx.listener(move |this, _, window, cx| {
                    this.input.update(cx, |s, cx| s.set_value(raw.clone(), window, cx));
                    window.focus(&this.input.focus_handle(cx), cx); cx.notify();
                })));
        }
        panel
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn notices_are_bounded_plain_text() {
        assert_eq!(command_notice(&json!({"status":"display","text":"# help\nbody"})), Some("display · # help\nbody".into()));
        assert!(command_notice(&json!({"status":"accepted","text":"x"})).is_none());
        assert!(command_notice(&json!({"status":"display","text":"x".repeat(16001)})).is_none());
        assert!(command_notice(&json!({"status":"display","text":"\u{1b}[1m"})).is_none());
    }
    #[test] fn command_field_preserves_captured_draft_even_if_phase_claims_acceptance() {
        use crate::conversation_state::{Admission, ConversationTarget, DraftReceipt, SendReceipt, SendOutcome};
        let draft = DraftReceipt { revision: 1, text: "/help".into(), attachment_ids: vec!["image".into()], reference_ids: vec!["reference".into()] };
        let receipt = SendReceipt { ticket: 1, epoch: 2, selection: 3, target: ConversationTarget::new_session("/project".into()), draft: draft.clone() };
        let value = json!({"target":receipt.target.wire(3),"phase":"accepted","command":{"status":"display","text":"help"}});
        let outcome = send_outcome(&receipt, &value);
        assert_eq!(outcome, SendOutcome::NotSent);
        let mut admission = Admission { attempt: Some(receipt.clone()), ..Default::default() };
        assert!(!admission.finish(&receipt, 2, &outcome, &draft));
        assert!(admission.attempt.is_none());
        let mut stale = value.clone(); stale["target"]["selectionRevision"] = json!(4);
        assert_eq!(send_outcome(&receipt, &stale), SendOutcome::Unknown);
    }
    #[test] fn local_and_shared_cores_remain_native() {
        for raw in ["/help", "/STATUS", "/credits", "/compact do this", "/model\ninvalid"] { assert!(native_command(raw)); }
        assert!(!native_command("/resource"));
    }
}
