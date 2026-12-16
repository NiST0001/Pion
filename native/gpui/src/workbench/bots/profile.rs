use super::*;

fn toggle_label(title: &str, enabled: bool) -> String {
    if enabled { format!("✓ {title} · 已启用") } else { format!("{title} · 已关闭") }
}

impl BotPanel {
    pub(super) fn profile(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let palette = self.palette;
        let new = self.form["botId"].is_null();
        let cognitive = self.form["settings"]["mode"] == "cognition";
        let mut identity = style::settings_card(if new { "新建智能体" } else { "智能体配置" }, label(&self.form["cwd"]), palette, cx)
            .child(style::actions()
                .child(self.action("back-bot", "返回", window, cx, |p,_| p.show(Page::List, Value::Null)))
                .child(self.action("submit-bot", if new { "创建" } else { "保存" }, window, cx, Self::submit)));
        if new {
            let mut mode = style::actions();
            for (key, title) in [("direct", "普通"), ("cognition", "心智")] {
                mode = mode.child(self.action(key, title, window, cx, move |p,_| p.form["settings"]["mode"] = json!(key))
                    .selected(self.form["settings"]["mode"] == key));
            }
            identity = identity.child(style::settings_row("模式", "创建后固定", palette).child(mode));
        } else {
            identity = identity.child(if cognitive { "心智模式" } else { "普通模式" });
            let archived = self.form["status"] == "archived";
            identity = identity.child(style::actions()
                .child(self.action("copy-bot", "复制已保存配置", window, cx, |p,cx|
                    p.send("copy", json!({"botId":p.form["botId"]}), cx)))
                .child(self.action("archive-bot", if archived { "恢复" } else { "归档" }, window, cx, move |p,cx|
                    p.send("archive", json!({"botId":p.form["botId"],"archived":!archived}), cx))));
        }
        identity = identity.child(self.field("/name", "名称", false, window, cx))
            .child(self.field("/description", "简介", false, window, cx))
            .child(self.pick("/model", "主模型", true, window, cx))
            .child(self.field("/instructions", "指令", true, window, cx))
            .child(self.field("/rule", "RULE.md", true, window, cx));
        if !cognitive {
            let auto = self.form["autoSoul"] == true;
            identity = identity.child(self.field("/soul", "SOUL.md", true, window, cx))
                .child(style::actions().child(self.action("auto-soul", if auto { "✓ 自动提炼 SOUL" } else { "自动提炼 SOUL" },
                    window, cx, move |p,_| p.form["autoSoul"] = json!(!auto)).selected(auto)))
                .child("启用后，从通用记忆中提炼沟通风格并更新 SOUL.md。每天（UTC）最多调用一次 openai-codex / gpt-6-luna · max，可能产生费用。");
        }
        let mut tools = style::actions();
        for key in ["read", "grep", "find", "ls", "write", "edit", "bash"] {
            let selected = rows(&self.form["tools"]).iter().any(|item| item == key);
            let title = if selected { format!("✓ {key}") } else { key.into() };
            tools = tools.child(self.action(key, &title, window, cx, move |p,_| {
                let list = p.form["tools"].as_array_mut().unwrap();
                if let Some(index) = list.iter().position(|item| item == key) { list.remove(index); }
                else { list.push(json!(key)); }
            }).selected(selected));
        }
        let mut body = style::settings_page(palette).child(identity.child(style::settings_row("编码工具", "", palette).child(tools)));
        if !new {
            let linked = rows(&self.form["projects"]);
            let mut projects = style::settings_card("外部代码项目", "保存后将所选路径提供给智能体。对话仍使用原文件空间，权限沿用项目设置。", palette, cx)
                .child(style::actions().child(self.action("bot-projects", "选择项目与工作树", window, cx,
                    |p,cx| p.send("projects", json!({}), cx))));
            for (i, cwd) in linked.iter().enumerate() {
                projects = projects.child(style::settings_row(label(cwd), "", palette).child(
                    self.action(("unlink-project",i), "移除关联", window, cx, move |p,_| {
                        p.form["projects"].as_array_mut().unwrap().remove(i);
                    })));
            }
            for (i, item) in self.projects.iter().enumerate() {
                let cwd = item["cwd"].clone();
                if cwd == self.form["cwd"] || linked.contains(&cwd) { continue; }
                projects = projects.child(style::settings_row(label(&item["title"]), label(&cwd), palette).child(
                    self.action(("link-project",i), "关联", window, cx, move |p,_| {
                        p.form["projects"].as_array_mut().unwrap().push(cwd.clone());
                    })));
            }
            body = body.child(projects);
        }
        {
            let mut plugins = style::settings_card("Pi 插件", if cognitive { "工作代理执行任务时加载所选插件的本机代码。" }
                else { "从下一轮对话起，所选插件会执行本机代码。" }, palette, cx);
            if self.form["pluginIds"].is_array() {
                let mut choices = style::actions();
                for (i, item) in self.plugins.iter().enumerate() {
                    let id = item["id"].clone();
                    let selected = rows(&self.form["pluginIds"]).contains(&id);
                    let title = format!("{}{}", if selected { "✓ " } else { "" }, label(&item["name"]));
                    choices = choices.child(self.action(("bot-plugin",i), &title, window, cx, move |p,_| {
                        let ids = p.form["pluginIds"].as_array_mut().unwrap();
                        if let Some(index) = ids.iter().position(|v| v == &id) { ids.remove(index); }
                        else { ids.push(id.clone()); }
                    }).selected(selected));
                }
                plugins = plugins.child(choices);
                if self.plugins.is_empty() { plugins = plugins.child("暂无已启用的本机插件。"); }
            } else {
                plugins = plugins.child(style::actions().child(self.action("bot-plugins", "选择插件", window, cx,
                    |p,cx| p.send("plugins", json!({"botId":p.form["botId"]}),cx))));
            }
            body = body.child(plugins);
        }
        if cognitive {
            let custom = self.form["settings"]["customStages"]["enabled"] == true;
            let orange = gpui::rgb(palette.selection_ink());
            let stages = self.action("custom", &toggle_label("自定义阶段", custom), window, cx,
                move |p,_| p.form["settings"]["customStages"]["enabled"] = json!(!custom))
                .selected(custom).when(custom, |b| b.text_color(orange));
            let reflection = self.form["settings"]["reflection"].as_str().unwrap_or("off");
            let mut options = style::actions();
            for (key, title) in [("off", "关闭反思"), ("quiet", "安静反思"), ("proactive", "允许主动发言")] {
                let selected = reflection == key;
                let text = if key == "off" {
                    if selected { "✓ 反思已关闭".into() } else { title.into() }
                } else { toggle_label(title, selected) };
                options = options.child(self.action(key, &text, window, cx, move |p,_| {
                    let settings = p.form["settings"].as_object_mut().unwrap();
                    if key == "off" { settings.remove("reflection"); }
                    else { settings.insert("reflection".into(), json!(key)); }
                }).selected(selected).when(selected && key != "off", |b| b.text_color(orange)));
            }
            body = body.child(style::settings_card("心智阶段", "理解、决策和行动分别调用模型。", palette, cx)
                .child(style::actions().child(stages))
                .child(style::settings_row("空闲反思", "开启后，空闲时也会调用模型，可能产生费用。", palette))
                .child(options));
            macro_rules! stage {
                ($role:literal, $title:literal) => {{
                    let mut card = style::settings_card($title, "", palette, cx)
                        .child(self.pick(concat!("/settings/models/", $role), "模型", true, window, cx))
                        .child(self.pick(concat!("/settings/thinkingLevels/", $role), "思考", false, window, cx));
                    if custom {
                        card = card.child(self.field(concat!("/settings/customStages/stages/", $role, "/prompt"), "提示词", true, window, cx))
                            .child(self.field(concat!("/settings/customStages/stages/", $role, "/outputSchema"), "输出格式", true, window, cx));
                    }
                    body = body.child(card);
                }};
            }
            stage!("understanding", "理解");
            stage!("decision", "决策");
            stage!("action", "行动");
            let auto = self.form["settings"]["workerProfile"]["mode"] == "auto";
            let mut worker = style::settings_card("工作代理", "", palette, cx).child(self.action("worker", if auto { "自动选模" } else { "固定模型" }, window, cx,
                move |p,_| p.form["settings"]["workerProfile"] = json!({"mode":if auto {"fixed"} else {"auto"}, "model":null, "thinkingLevel":null})));
            if !auto {
                worker = worker.child(self.pick("/settings/workerProfile/model", "模型", true, window, cx))
                    .child(self.pick("/settings/workerProfile/thinkingLevel", "思考", false, window, cx));
            }
            body = body.child(worker);
        }
        let mut memory = style::settings_card("长期记忆", if cognitive { "pgvector · LM Studio" }
            else { "Hindsight · 选择摄取模型并保存后，每轮提取记忆会额外调用该模型，可能产生费用。" }, palette, cx)
            .child(div().w_full().flex().items_end().gap_2()
                .child(div().flex_1().min_w_0().child(self.field("/port", "LM Studio 嵌入服务端口", false, window, cx)))
                .child(self.refresh_button(true, window, cx)));
        if let Some(model) = self.form["embedding"]["identifier"].as_str() {
            memory = memory.child(style::settings_row("嵌入模型", model, palette));
        }
        for (index, item) in self.models.embeddings.iter().enumerate() {
            let selection = item.clone();
            memory = memory.child(style::actions().child(self.action(("embedding", index), label(&item["identifier"]), window, cx,
                move |p,_| p.form["embedding"] = selection.clone()).selected(self.form["embedding"] == *item)));
        }
        memory = memory.child(self.pick("/settings/memoryProfile/model", if cognitive { "记忆模型" } else { "摄取模型" }, true, window, cx))
            .child(self.pick("/settings/memoryProfile/thinkingLevel", "思考", false, window, cx));
        if !cognitive {
            let daily = self.form["maintenance"]["enabled"] == true;
            if self.form["settings"]["memoryProfile"]["model"].is_object() {
                memory = memory.child(style::actions().child(self.action("clear-collection", "清除摄取模型", window, cx, |p,_| {
                    p.form["settings"]["memoryProfile"]["model"] = Value::Null;
                })));
            }
            memory = memory.child(style::actions().child(self.action("daily", if daily { "✓ 每日补收历史" } else { "每日补收历史" },
                window, cx, move |p,_| p.form["maintenance"]["enabled"] = json!(!daily)).selected(daily)));
            if daily {
                memory = memory.child(self.field("/maintenance/localTime", "每日时间（本机 HH:MM）", false, window, cx))
                    .child("配置摄取和嵌入模型后，空闲时逐条补收历史，直至完成或暂停。历史较长时可能产生较多模型费用。");
            }
        }
        body.child(memory).child(style::actions()
            .child(self.action("cancel-bot", "返回", window, cx, |p,_| p.show(Page::List, Value::Null)))
            .child(self.action("save-bot", if new { "创建" } else { "保存" }, window, cx, Self::submit)))
    }
}
