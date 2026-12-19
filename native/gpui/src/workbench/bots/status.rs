use super::*;
use gpui_base::MotionReveal;
use pion_ui::animation::Disclosure;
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

    fn toggle_agent(&mut self, key: String, cx: &mut Context<Self>) {
        self.agent_folds.entry(key).or_insert_with(|| Disclosure::new(false))
            .toggle(cx.reduce_motion() || self.palette == NativePalette::Contrast);
        self.fold_frame = Some(cx.background_executor().now());
        cx.notify();
    }

    fn agent_card(&self, name: &str, agent: &Value, run: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let palette = self.palette;
        let info = if run.is_object() { run } else { agent };
        let model = &info["model"];
        let status = state(agent, run);
        let key = agent["session"].as_str().or(agent["role"].as_str()).unwrap_or_else(|| label(&run["role"]));
        let fold = self.agent_folds.get(key);
        let open = fold.is_some_and(|f| f.open);
        let amount = fold.map_or(0., |f| f.amount);
        let id = ElementId::from(format!("bot-run-{}-{key}", label(&self.selected["botId"])));
        let target = key.to_owned();
        let enabled = self.enabled && self.wire.scope().active;
        let toggle = Button::new(id.clone()).w_full().min_w_0().h_auto().py_1().border_0().disabled(!enabled)
            .aria_expanded(open).accessibility_label(format!("{name}，{status}，运行详情"))
            .when(enabled, |b| b.cursor_pointer()).focus_visible(|s| s.underline())
            .child(div().w_full().flex().items_center().justify_between().flex_wrap().gap_2()
                .child(div().text_size(px(22.)).font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(gpui::rgb(palette.colors().text)).child(format!("{}  {name}", if open { "▾" } else { "›" })))
                .child(div().text_color(gpui::rgb(palette.selection_ink())).child(status)))
            .on_click(cx.listener(move |panel, event, _, cx| {
                if crate::controls::primary_activation(event) { panel.toggle_agent(target.clone(), cx); }
            }));
        let mut card = style::settings_surface(palette, cx)
            .child(style::panel_feedback(toggle, id, self.wire.scope().epoch, enabled, false, palette, window, cx));
        if model.is_object() {
            card = card.child(format!("{} / {} · 思考 {}", label(&model["provider"]), label(&model["id"]),
                info["thinkingLevel"].as_str().unwrap_or("默认")));
        }
        if let Some(start) = run["started"].as_f64() {
            let mut line = format!("{} · {}", if run["reflection"] == true { "空闲反思" } else { "开始" }, absolute(start));
            let end = if run["status"] == "running" { &self.facts["now"] } else { &run["ended"] };
            if let Some(end) = end.as_f64() { line.push_str(&format!(" · 耗时 {}", duration_label(end - start))); }
            if let Some(tokens) = run["tokens"].as_u64() { line.push_str(&format!(" · {tokens} Token")); }
            card = card.child(style::settings_hint(&line, palette));
        }
        if amount == 0. { return card; }
        let mut detail = div().w_full().min_w_0().flex().flex_col().gap_2();
        if let Some(session) = agent["session"].as_str() { detail = detail.child(format!("会话  {session}")); }
        if let Some(id) = run["runId"].as_str().or_else(|| agent["runId"].as_str()) { detail = detail.child(format!("运行  {id}")); }
        if let Some(end) = run["ended"].as_f64() { detail = detail.child(format!("结束  {}", absolute(end))); }
        let usage = &run["usage"];
        if usage.is_object() {
            detail = detail.child(format!("Token · 输入 {} · 输出 {} · 缓存读取 {} · 缓存写入 {}",
                usage["input"], usage["output"], usage["cacheRead"], usage["cacheWrite"]));
        }
        if let Some(task) = run["task"].as_str() { detail = detail.child(format!("任务：{task}")); }
        let tools = rows(&run["tools"]);
        if !tools.is_empty() {
            detail = detail.child(format!("工具调用 · {} 次", tools.len()));
            for tool in tools {
                detail = detail.child(format!("{}  {}", absolute(tool["at"].as_f64().unwrap_or_default()), label(&tool["label"])));
            }
        }
        for (field, title) in [("output", "执行结果"), ("error", "错误")] {
            if let Some(text) = run[field].as_str().filter(|s| !s.is_empty()) {
                detail = detail.child(style::settings_hint(title, palette)).child(text.to_owned());
            }
        }
        let last = &self.facts["cognition"];
        if let (Some(at), Some(text)) = (last["time"].as_f64(), last[key].as_str())
            && matches!(key, "understanding" | "decision") {
            detail = detail.child(style::settings_hint(&format!("上次保存的对话 · {} · 召回 {} 条记忆",
                absolute(at), rows(&last["recalled"]).len()), palette));
            if run["output"].as_str() != Some(text) { detail = detail.child(text.to_owned()); }
        } else if !run.is_object() {
            detail = detail.child(style::settings_hint(if key == "memory" {
                "行动代理登记记忆任务后，成功回复时开始整理。"
            } else { "本次连接尚未收到该代理的运行详情。" }, palette));
        }
        card.child(MotionReveal::new(format!("bot-run-body-{key}"), amount, detail.into_any_element()))
    }

    pub(super) fn status(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let now = cx.background_executor().now();
        let dt = self.fold_frame.take().map_or(0., |last| now.duration_since(last).as_secs_f64());
        for fold in self.agent_folds.values_mut() {
            fold.advance(dt, cx.reduce_motion() || self.palette == NativePalette::Contrast);
            if fold.moving() { self.fold_frame = Some(now); }
        }
        if self.fold_frame.is_some() { window.request_animation_frame(); }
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
            body = body.child(self.agent_card(title, agent, &agent["run"], window, cx));
        }
        for (i, worker) in rows(&s["workers"]).iter().enumerate() {
            body = body.child(self.agent_card(&format!("工作代理 {}", i + 1), worker, &worker["run"], window, cx));
        }
        for run in rows(&s["collection"]) {
            let title = if run["role"] == "daily" { "每日补收" } else { "记忆提炼" };
            body = body.child(self.agent_card(title, &Value::Null, run, window, cx));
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
