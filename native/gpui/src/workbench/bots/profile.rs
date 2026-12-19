use super::*;
use crate::system::file_picker::{self, Mode, PickerOutcome, WindowPicker};
use gpui::EntityInputHandler;

fn same_embedding(saved: &Value, item: &Value) -> bool {
    // A saved preset and the current catalog may describe the same revision differently.
    ["identifier", "port", "modelRevision"].iter().all(|&field| saved[field] == item[field])
}

fn reflection_mode(settings: &Value) -> (&'static str, Option<&'static str>) {
    match settings["reflection"].as_str() {
        Some("quiet") => ("安静反思", Some("proactive")),
        Some("proactive") => ("允许主动发言", None),
        _ => ("已关闭", Some("quiet")),
    }
}

impl BotPanel {
    fn choice(&self, id: impl Into<ElementId>, title: &str, selected: bool, window: &mut Window, cx: &mut Context<Self>,
        change: impl Fn(&mut Self) + 'static) -> style::Projected<Button> {
        let label = if selected { format!("✓ {title}") } else { title.to_owned() };
        self.action(id, label, window, cx, move |p, _| change(p))
            .selected(selected).when(selected, |b| b.text_color(gpui::rgb(self.palette.selection_ink())))
    }

    fn cycle_reflection(&mut self) {
        let settings = &mut self.form["settings"];
        if let Some(next) = reflection_mode(settings).1 {
            settings["reflection"] = json!(next);
        } else {
            settings.as_object_mut().unwrap().remove("reflection");
        }
    }

    fn directory_row(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let enabled = self.ready() && cx.has_global::<WindowPicker>();
        let button = style::action("bot-directory", "选择目录…", enabled, self.wire.scope().epoch, self.palette, window, cx)
            .on_click(cx.listener(|panel, event, window, cx| {
                if !panel.ready() || !crate::controls::primary_activation(event) { return; }
                let Some(Field::Line(name)) = panel.fields.get("/name") else { return };
                let owner = name.entity_id();
                if panel.fields.values().any(|field| match field {
                    Field::Line(input) => input.update(cx, |s, cx| s.marked_text_range(window, cx).is_some()),
                    Field::Body(input) => input.update(cx, |s, cx| s.marked_text_range(window, cx).is_some()),
                }) { return; }
                panel.picker.retire();
                file_picker::choose(Mode::Directory, window, cx, move |panel, _, outcome, _, cx| {
                    panel.picked_directory(owner, outcome);
                    cx.notify();
                });
            }));
        let actions = style::actions().child(button).when(self.create_directory.is_some(), |row| {
            row.child(self.action("bot-default-directory", "恢复默认", window, cx, |panel, _| panel.create_directory = None))
        });
        let path = self.create_directory.as_ref().unwrap_or(&self.default_directory);
        style::settings_row("创建位置", "在所选目录下按智能体名称新建文件夹", self.palette).child(actions)
            .child(div().w_full().min_w_0().text_color(gpui::rgb(self.palette.selection_ink())).child(path.clone()))
    }

    fn picked_directory(&mut self, owner: gpui::EntityId, outcome: PickerOutcome) {
        if !matches!(self.fields.get("/name"), Some(Field::Line(name)) if name.entity_id() == owner) { return; }
        match outcome {
            PickerOutcome::Selected(paths) => match file_picker::chosen_path(&paths) {
                Ok(path) => {
                    self.create_directory = (path != self.default_directory).then(|| path.to_owned());
                    self.error = None;
                }
                Err(message) => self.error = Some(message.into()),
            },
            PickerOutcome::Unknown(message) => self.error = Some(message),
            PickerOutcome::Cancelled => {}
        }
    }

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
                mode = mode.child(self.choice(key, title, self.form["settings"]["mode"] == key, window, cx,
                    move |p| p.form["settings"]["mode"] = json!(key)));
            }
            identity = identity.child(style::settings_row("模式", "创建后固定", palette).child(mode));
        } else {
            identity = identity.child(div().text_color(gpui::rgb(palette.selection_ink()))
                .child(if cognitive { "心智模式" } else { "普通模式" }));
            let archived = self.form["status"] == "archived";
            identity = identity.child(style::actions()
                .child(self.action("copy-bot", "复制已保存配置", window, cx, |p,cx|
                    p.send("copy", json!({"botId":p.form["botId"]}), cx)))
                .child(self.action("archive-bot", if archived { "恢复" } else { "归档" }, window, cx, move |p,cx|
                    p.send("archive", json!({"botId":p.form["botId"],"archived":!archived}), cx))));
        }
        identity = identity.child(self.field("/name", "名称", false, window, cx))
            .when(new, |card| card.child(self.directory_row(window, cx)))
            .child(self.field("/description", "简介", false, window, cx))
            .child(self.pick("/model", "主模型", true, window, cx))
            .child(self.pick("/settings/mainThinkingLevel", "思考等级", false, window, cx))
            .child(self.field("/settings/contextTurns", "近期对话轮数（一问一答为一轮）", false, window, cx))
            .child(self.field("/settings/contextTokens", "近期消息 Token 预算", false, window, cx))
            .child(self.field("/instructions", "指令", true, window, cx))
            .child(self.field("/rule", "RULE.md", true, window, cx));
        if !cognitive {
            let auto = self.form["autoSoul"] == true;
            identity = identity.child(self.field("/soul", "SOUL.md", true, window, cx))
                .child(style::actions().child(self.choice("auto-soul", "自动提炼 SOUL", auto, window, cx,
                    move |p| p.form["autoSoul"] = json!(!auto))))
                .child("启用后，从通用记忆中提炼沟通风格并更新 SOUL.md。每天（UTC）最多调用一次 openai-codex / gpt-6-luna · max，可能产生费用。");
        }
        let mut tools = style::actions();
        for key in ["read", "grep", "find", "ls", "write", "edit", "bash"] {
            let selected = rows(&self.form["tools"]).iter().any(|item| item == key);
            tools = tools.child(self.choice(key, key, selected, window, cx, move |p| {
                let list = p.form["tools"].as_array_mut().unwrap();
                if let Some(index) = list.iter().position(|item| item == key) { list.remove(index); }
                else { list.push(json!(key)); }
            }));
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
                    choices = choices.child(self.choice(("bot-plugin",i), label(&item["name"]), selected, window, cx, move |p| {
                        let ids = p.form["pluginIds"].as_array_mut().unwrap();
                        if let Some(index) = ids.iter().position(|v| v == &id) { ids.remove(index); }
                        else { ids.push(id.clone()); }
                    }));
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
            let stages = self.choice("custom", if custom { "自定义阶段 · 已启用" } else { "自定义阶段 · 已关闭" },
                custom, window, cx, move |p| p.form["settings"]["customStages"]["enabled"] = json!(!custom));
            let (title, _) = reflection_mode(&self.form["settings"]);
            let reflection = self.choice("reflection", title, true, window, cx, Self::cycle_reflection)
                .w(px(184.)).accessibility_label(format!("空闲反思：{title}，点击切换"));
            body = body.child(style::settings_card("心智阶段", "理解、决策和行动分别调用模型。", palette, cx)
                .child(style::actions().child(stages))
                .child(style::settings_row("空闲反思", "开启后，空闲时也会调用模型，可能产生费用。", palette)
                    .child(reflection)));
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
            let mut worker = style::settings_card("工作代理", "", palette, cx).child(self.choice("worker",
                if auto { "自动选模" } else { "固定模型" }, true, window, cx,
                move |p| p.form["settings"]["workerProfile"] = json!({"mode":if auto {"fixed"} else {"auto"}, "model":null, "thinkingLevel":null})));
            if !auto {
                worker = worker.child(self.pick("/settings/workerProfile/model", "模型", true, window, cx))
                    .child(self.pick("/settings/workerProfile/thinkingLevel", "思考", false, window, cx));
            }
            body = body.child(worker);
        }
        let mut memory = style::settings_card("长期记忆", if cognitive { "pgvector" }
            else { "Hindsight dev4 支持 1024 和 4096 维。配置记忆提炼模型和嵌入模型后，按近期对话轮数批量提炼，超出 Token 预算时提前提炼移出的内容，可能产生费用。" }, palette, cx)
            .child(self.pick(embeddings::SOURCE, "嵌入来源", true, window, cx));
        if self.form["embeddingProvider"].is_string() {
            memory = memory.child(self.provider_fields(window, cx));
        } else {
            memory = memory.child(div().w_full().flex().items_end().gap_2()
                .child(div().flex_1().min_w_0().child(self.field("/port", "LM Studio 嵌入服务端口", false, window, cx)))
                .child(self.refresh_button(true, window, cx)));
            if let Some(model) = self.form["embedding"]["identifier"].as_str() {
                memory = memory.child(style::settings_row("嵌入模型", "", palette)
                    .child(div().text_color(gpui::rgb(palette.selection_ink())).child(model.to_owned())));
            }
            for (index, item) in self.models.embeddings.iter().enumerate() {
                let name = label(&item["identifier"]);
                let title = item["dimensions"].as_u64().map_or_else(|| name.to_owned(), |n| format!("{name} · {n} 维"));
                let selection = item.clone();
                memory = memory.child(style::actions().child(self.choice(("embedding", index), &title,
                    same_embedding(&self.form["embedding"], item), window, cx, move |p| p.form["embedding"] = selection.clone())));
            }
        }
        memory = memory.child(self.pick("/settings/memoryProfile/model", if cognitive { "记忆模型" } else { "记忆提炼模型" }, true, window, cx))
            .child(self.pick("/settings/memoryProfile/thinkingLevel", "思考", false, window, cx));
        if cognitive {
            let auto = self.form["settings"]["autoMemory"] != false;
            memory = memory.child(style::actions()
                .child(self.choice("auto-memory", "按轮数自动提炼", auto, window, cx,
                    |p| p.form["settings"]["autoMemory"] = json!(true)))
                .child(self.choice("model-memory", "模型自主决定", !auto, window, cx,
                    |p| p.form["settings"]["autoMemory"] = json!(false))))
                .child("配置嵌入模型后，自动模式按近期对话轮数批量提炼，超出 Token 预算时提前提炼移出的内容。模型自主决定时由行动代理按需发起。可能产生模型和嵌入费用。");
        } else {
            let daily = self.form["maintenance"]["enabled"] == true;
            if self.form["settings"]["memoryProfile"]["model"].is_object() {
                memory = memory.child(style::actions().child(self.action("clear-collection", "清除记忆提炼模型", window, cx, |p,_| {
                    p.form["settings"]["memoryProfile"]["model"] = Value::Null;
                })));
            }
            memory = memory.child(style::actions().child(self.choice("daily", "每日补收历史", daily, window, cx,
                move |p| p.form["maintenance"]["enabled"] = json!(!daily))));
            if daily {
                memory = memory.child(self.field("/maintenance/localTime", "每日时间（本机 HH:MM）", false, window, cx))
                    .child("配置记忆提炼模型和嵌入模型后，空闲时逐条补收历史，直至完成或暂停。历史较长时可能产生较多模型费用。");
            }
        }
        body.child(memory).child(style::actions()
            .child(self.action("cancel-bot", "返回", window, cx, |p,_| p.show(Page::List, Value::Null)))
            .child(self.action("save-bot", if new { "创建" } else { "保存" }, window, cx, Self::submit)))
    }
}

#[test]
fn embedding_selection_tracks_the_model_revision_across_catalog_formats() {
    let saved = json!({"identifier":"custom", "port":2345, "modelRevision":"a", "profile":"BAAI/bge-m3"});
    let mut item = json!({"identifier":"custom", "port":2345, "modelRevision":"a", "dimensions":1024});
    assert!(same_embedding(&saved, &item));
    item["modelRevision"] = json!("b");
    assert!(!same_embedding(&saved, &item));
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn creation_directory_belongs_to_the_original_form_and_only_the_create_request() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let draft = json!({"name":"旅伴", "settings":{"mode":"direct","contextTurns":12,"contextTokens":48000}});
        let panel = cx.new(|_| {
            let mut panel = BotPanel::new(Default::default(), false);
            panel.wire.set_scope(BusinessScope { epoch: 1, target: None, selection: 1, active: true });
            panel.show(Page::Profile, draft.clone());
            panel
        });
        let window = cx.open_window(Default::default(), |window, cx|
            cx.new(|cx| gpui_base::Root::new(panel.clone(), window, cx))).unwrap();
        gpui::AnyWindowHandle::from(window).update(cx, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        }).unwrap();
        let Field::Line(name) = &panel.read(cx).fields["/name"] else { unreachable!() };
        let owner = name.entity_id();
        let sent = Rc::new(Cell::new(None));
        let sink = sent.clone();
        let sub = cx.subscribe(&panel, move |_, req: &BusinessRequest, _| sink.set(Some(req.params.clone())));
        cx.to_async().spawn(async move |cx| {
            let _sub = sub;
            let path = "/资料/智能体 空间";
            let selected = || PickerOutcome::Selected(vec![path.into()]);
            cx.update(|cx| panel.update(cx, |p, cx| {
                p.picked_directory(owner, selected());
                p.picked_directory(owner, PickerOutcome::Cancelled);
                assert_eq!(p.create_directory.as_deref(), Some(path));
                p.submit(cx);
            }));
            let request = sent.take().unwrap();
            assert_eq!(request["operation"], "create");
            assert_eq!(request["args"]["directory"], path);
            assert_eq!(request["args"]["draft"]["name"], "旅伴");
            assert_eq!(request["args"]["draft"]["settings"]["contextTurns"], 12);
            assert_eq!(request["args"]["draft"]["settings"]["contextTokens"], 48000);
            assert!(request["args"]["draft"].get("directory").is_none());
            cx.update(|cx| panel.update(cx, |p, _| {
                p.show(Page::Profile, draft);
                p.picked_directory(owner, selected());
                assert!(p.create_directory.is_none());
            }));
            cx.update(|cx| cx.quit());
        }).detach();
    });
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn reflection_cycles_through_two_modes_and_omits_the_disabled_setting_on_save() {
    gpui_platform::headless().run(|cx| {
        let panel = cx.new(|_| {
            let mut panel = BotPanel::new(Rc::new(Cell::new(0)), false);
            panel.wire.set_scope(BusinessScope { epoch: 1, target: None, selection: 1, active: true });
            panel.show(Page::Profile, json!({"botId":"bot", "settings":{"mode":"cognition"}}));
            panel
        });
        let sent = Rc::new(Cell::new(None));
        let sink = sent.clone();
        let sub = cx.subscribe(&panel, move |_, req: &BusinessRequest, _| sink.set(Some(req.clone())));
        cx.to_async().spawn(async move |cx| {
            let _sub = sub;
            for (title, mode) in [("已关闭", None), ("安静反思", Some("quiet")),
                ("允许主动发言", Some("proactive")), ("已关闭", None)] {
                cx.update(|cx| panel.update(cx, |p, cx| {
                    assert_eq!(reflection_mode(&p.form["settings"]).0, title);
                    p.submit(cx);
                }));
                let req = sent.take().unwrap();
                assert_eq!(req.params["operation"], "save");
                let settings = &req.params["args"]["draft"]["settings"];
                assert_eq!(settings["mode"], "cognition");
                assert_eq!(settings.get("reflection").cloned(), mode.map(|name| json!(name)));
                cx.update(|cx| panel.update(cx, |p, _| {
                    p.wire.rejected(req.ticket);
                    p.cycle_reflection();
                }));
            }
            cx.update(|cx| cx.quit());
        }).detach();
    });
}
