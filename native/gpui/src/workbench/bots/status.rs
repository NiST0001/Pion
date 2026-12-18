use super::*;
use pion_native_dev::conversation_time::{absolute, duration_label};
use std::time::{Duration, Instant};

fn state(agent: &Value, run: &Value) -> &'static str {
    if agent["closed"] == true { return "已结束会话"; }
    match label(&run["status"]) {
        "running" => "运行中", "completed" => "已完成", "failed" => "失败",
        "aborted" => "已中止", "disconnected" => "连接已断开，结果未知",
        _ => "本次连接暂无记录",
    }
}

impl BotPanel {
    pub(crate) fn status_panel(tickets: Rc<Cell<u64>>) -> Self {
        Self { follow_page: Some(Page::Status), ..Self::new(tickets, false) }
    }

    pub(super) fn read_status(&mut self, cx: &mut Context<Self>) {
        self.status_read = Some(Instant::now());
        self.send("status", json!({"botId": self.selected["botId"]}), cx);
    }

    pub(crate) fn refresh_status(&mut self, now: Instant, cx: &mut Context<Self>) {
        if self.page == Page::Status && self.ready() && self.error.is_none()
            && self.status_read.is_some_and(|last| now.duration_since(last) >= Duration::from_secs(2)) {
            self.read_status(cx);
        }
    }

    fn agent_card(&self, name: &str, agent: &Value, run: &Value, cx: &gpui::App) -> Div {
        let palette = self.palette;
        let info = if run.is_object() { run } else { agent };
        let model = &info["model"];
        let status = state(agent, run);
        let mut card = style::settings_card(name, "", palette, cx)
            .child(div().text_color(gpui::rgb(palette.selection_ink())).child(status));
        if model.is_object() {
            card = card.child(format!("{} / {} · 思考 {}", label(&model["provider"]), label(&model["id"]),
                info["thinkingLevel"].as_str().unwrap_or("默认")));
        }
        if let Some(session) = agent["session"].as_str() { card = card.child(format!("会话  {session}")); }
        if let Some(id) = run["runId"].as_str().or_else(|| agent["runId"].as_str()) { card = card.child(format!("运行  {id}")); }
        if let Some(start) = run["started"].as_f64() {
            let mut line = format!("{} · {}", if run["reflection"] == true { "空闲反思" } else { "开始" }, absolute(start));
            let end = if run["status"] == "running" { &self.facts["now"] } else { &run["ended"] };
            if let Some(end) = end.as_f64() { line.push_str(&format!(" · 耗时 {}", duration_label(end - start))); }
            if let Some(tokens) = run["tokens"].as_u64() { line.push_str(&format!(" · {tokens} Token")); }
            card = card.child(style::settings_hint(&line, palette));
        }
        if let Some(error) = run["error"].as_str() { card = card.child(error.to_owned()); }
        card
    }

    pub(super) fn status(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (s, palette) = (&self.facts, self.palette);
        let mut body = style::settings_page(palette).child(style::settings_header(label(&self.selected["name"]), "智能体状态", palette)
            .child(self.action("refresh-status", "刷新", window, cx, Self::read_status)));
        let cognitive = s["cognitive"] == true;
        if cognitive {
            let mood = &s["emotion"];
            let mut card = style::settings_card("情绪与状态", "", palette, cx)
                .child(div().text_size(px(24.)).text_color(gpui::rgb(palette.selection_ink()))
                    .child(mood["emotion"].as_str().unwrap_or("暂无情绪记录").to_owned()));
            if let Some(value) = mood["state"].as_str() { card = card.child(value.to_owned()); }
            if let Some(at) = mood["updatedAt"].as_f64() { card = card.child(style::settings_hint(&absolute(at), palette)); }
            body = body.child(card);
        }
        for agent in rows(&s["agents"]) {
            let title = match label(&agent["role"]) {
                "understanding" => "理解代理", "decision" => "决策代理", "memory" => "记忆代理",
                _ if cognitive => "行动代理", _ => "主模型",
            };
            body = body.child(self.agent_card(title, agent, &agent["run"], cx));
        }
        for (i, worker) in rows(&s["workers"]).iter().enumerate() {
            body = body.child(self.agent_card(&format!("工作代理 {}", i + 1), worker, &worker["run"], cx));
        }
        for run in rows(&s["collection"]) {
            let title = if run["role"] == "daily" { "每日补收" } else { "记忆摄取" };
            body = body.child(self.agent_card(title, &Value::Null, run, cx));
        }
        let last = &s["cognition"];
        if let Some(time) = last["time"].as_f64() {
            body = body.child(style::settings_card("最近一次理解与决策", "", palette, cx)
                .child(style::settings_hint(&format!("{} · 召回 {} 条记忆", absolute(time), rows(&last["recalled"]).len()), palette))
                .child(format!("理解：{}", label(&last["understanding"]))).child(format!("决策：{}", label(&last["decision"]))));
        }
        let traits = rows(&s["personality"]["traits"]);
        if !traits.is_empty() {
            body = body.child(style::settings_card("人格", "", palette, cx)
                .children(traits.iter().map(|item| label(&item["summary"]).to_owned())));
        }
        let review = &s["reflection"];
        if review.is_object() {
            let mut card = style::settings_card("空闲反思", "", palette, cx);
            if let Some(text) = review["strategy"].as_str() { card = card.child(text.to_owned()); }
            for (key, name) in [("lastReviewAt", "最近反思"), ("lastMessageAt", "最近主动发言")] {
                if let Some(at) = review[key].as_f64() { card = card.child(format!("{name}：{}", absolute(at))); }
            }
            body = body.child(card);
        }
        let daily = &s["daily"];
        if daily.is_object() {
            let progress = match label(&daily["state"]) {
                "running" => "进行中", "completed" => "已完成", "partial" => "部分完成", "failed" => "失败", _ => "未知",
            };
            body = body.child(style::settings_card("补收进度", "", palette, cx)
                .child(format!("{progress} · 已处理 {} / {} 条 · {} 次操作", daily["nextEntry"], daily["total"], daily["operations"])));
        }
        let soul = &s["soul"];
        if soul.is_object() {
            let enabled = if soul["enabled"] == true { "已开启" } else { "已关闭" };
            let result = match label(&soul["state"]) {
                "ready" => "已更新", "running" => "提炼中", "failed" => "失败", _ => "暂无记录",
            };
            body = body.child(style::settings_card("SOUL 提炼", "", palette, cx).child(format!("{enabled} · {result}")));
        }
        let error = &s["lastError"];
        if let Some(text) = error["text"].as_str() {
            let mut card = style::settings_card("最近错误", "", palette, cx).child(text.to_owned());
            if let Some(at) = error["time"].as_f64() { card = card.child(style::settings_hint(&absolute(at), palette)); }
            body = body.child(card);
        }
        body
    }
}
