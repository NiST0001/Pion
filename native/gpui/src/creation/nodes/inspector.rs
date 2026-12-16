//! The inspector edits one selected node. Connections refer to node IDs, never
//! to the asset that happened to be selected at drag time.
use super::*;
use gpui::AnyElement;
use style::PickerChoice;

const ASSET: &str = "node-asset";
const SOURCE: &str = "node-source";
const MODEL: &str = "node-model";
type Choice = PickerChoice<(String, String)>;

fn choice(key: &str, title: impl Into<String>, detail: impl Into<String>) -> Choice {
    Choice { label: title.into(), value: (key.to_owned(), detail.into()) }
}

impl CreationPanel {
    fn node_picker(&self, name: &'static str, title: &str, choices: Vec<Choice>, window: &mut Window, cx: &mut Context<Self>,
        select: impl Fn(&mut Self, String, &mut Context<Self>) + 'static) -> AnyElement {
        let focus = window.use_keyed_state(format!("{name}-focus"), cx, |_, cx| cx.focus_handle().tab_stop(true)).read(cx).clone();
        let key = self.selected.clone();
        self.picker.render_with_search(style::PickerView {
            id: name, kind: name, title: title.to_owned(), choices: choices.into(), enabled: self.ready(), focus: &focus,
            palette: self.palette, group: |(_, details)| (!details.is_empty()).then_some(details),
        }, Some("搜索名称或编号"), move |this: &mut Self| {
            (this.page == CreationPage::Nodes && this.ready() && this.selected == key).then_some(&mut this.picker)
        }, |_| {}, move |this, (value, _), cx| {
            this.picker.retire();
            select(this, value, cx);
            cx.notify();
        }, window, cx)
    }

    fn node_output(&self, node: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let assets = &self.data["project"]["assets"];
        let mut choices = Vec::new();
        if self.picker.is_open(ASSET) {
            choices.push(choice("", "自动 · 最新创作结果", "随节点任务更新"));
            for (i, asset) in rows(assets).iter().enumerate().rev().filter(|(_, a)| kind(a) == kind(node)) {
                let info = if let Some(duration) = asset["duration"].as_f64() { format!("{duration:.2} 秒") }
                    else if asset["width"].is_number() { format!("{}×{}", asset["width"], asset["height"]) } else { String::new() };
                choices.push(choice(id(asset), format!("#{} · {}", i + 1, label(&asset["name"])), format!("{info}  {}", label(&asset["folder"]))));
            }
        }
        let output = label(&self.data["nodeOutputs"][id(node)]);
        let pinned = node["assetId"].is_string();
        let name = if pinned { "固定素材" } else { "自动" };
        let title = find(assets, output).map(|a| format!("{name} · {}", label(&a["name"]))).unwrap_or_else(|| "选用素材库中的原件…".into());
        let picker = self.node_picker(ASSET, &title, choices, window, cx, |this, asset, cx| {
            this.node_edit(Some(json!({"op":"set", "id":this.selected, "assetId":asset})), cx);
        });
        let mut body = div().flex_none().min_w_0().flex().flex_col().gap_1().child(studio::caption("输出", p)).child(picker);
        if pinned && (kind(node) != "audio" || rows(&node["inputs"]).is_empty()) {
            body = body.child(self.action("node-unpin", "切回创作", window, cx, |this, cx| {
                this.node_edit(Some(json!({"op":"set", "id":this.selected, "assetId":""})), cx);
            }));
        }
        body
    }

    fn node_inputs(&self, node: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let nodes = self.node_list();
        let inputs = rows(&node["inputs"]);
        let mut body = div().flex_none().min_w_0().flex().flex_col().gap_1();
        let mut choices = Vec::new();
        if self.picker.is_open(SOURCE) {
            for (i, n) in nodes.iter().enumerate() {
                if n == node || inputs.contains(&n["id"]) || kind(node) == "image" && kind(n) != "image"
                    || kind(node) == "audio" && kind(n) == "image" { continue; }
                let asset = find(&self.data["project"]["assets"], label(&self.data["nodeOutputs"][id(n)]));
                let details = asset.map_or_else(|| label(&n["prompt"]), |a| label(&a["name"]));
                choices.push(choice(id(n), title(n, i), details.lines().next().unwrap_or("尚无输出")));
            }
        }
        let add = self.node_picker(SOURCE, &format!("输入 · {}  ＋ 连接节点", inputs.len()), choices, window, cx, |this, from, cx| {
            this.node_edit(Some(json!({"op":"connect", "id":this.selected, "from":from})), cx);
        });
        body = body.child(add);
        for (i, source) in inputs.iter().enumerate() {
            let Some((index, n)) = nodes.iter().enumerate().find(|(_, n)| n["id"] == *source) else { continue };
            let from = id(n).to_owned();
            let asset = find(&self.data["project"]["assets"], label(&self.data["nodeOutputs"][&from]));
            let name = asset.map_or("尚无输出", |a| label(&a["name"]));
            let tag = format!("{}. {} · {name}", i + 1, title(n, index));
            let unlink = self.action(format!("node-unlink-{from}"), "断开", window, cx, move |this, cx| {
                this.node_edit(Some(json!({"op":"disconnect", "id":this.selected, "from":from})), cx);
            }).h(px(27.)).flex_none().px_2().text_size(px(14.));
            body = body.child(div().flex().items_center().gap_1().child(studio::caption(&tag, p).flex_1().truncate()).child(unlink));
        }
        body
    }

    fn node_model(&self, node: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let state = &node["settings"];
        let p = self.palette;
        let video = kind(node) == "video";
        let media = if video { "video" } else { "image" };
        let cache = if video { "videoModels" } else { "imageModels" };
        let services = if video { providers::VIDEO } else { providers::IMAGE };
        let provider = services.iter().find(|(key, _)| state["provider"] == *key).map_or(services[0].0, |s| s.0);
        let mut header = style::actions().gap_1();
        for &(key, name) in services {
            let action = self.action(format!("node-service-{key}"), name, window, cx, move |this, cx| {
                if provider == key { return; }
                this.picker.retire();
                this.node_settings(cx, |s| *s = json!({"provider":key}));
            }).px_2().h(px(28.)).text_size(px(14.));
            header = header.child(studio::active(action, key == provider, p, window, cx));
        }
        let mut body = div().flex().flex_col().flex_none().min_w_0().gap_2();
        if provider == "codex" {
            let models = images::CODEX_MODELS.iter().map(|&(key, name)| choice(key, name, "Codex")).collect();
            let model = state["model"].as_str().unwrap_or(images::CODEX_MODELS[0].0);
            let spec = json!({"qualities":["auto","low","medium","high"],"sizes":["auto","1024x1024","1536x1024","1024x1536"]});
            return body.child(header).child(self.node_picker(MODEL, model, models, window, cx, |this, model, cx| {
                this.node_settings(cx, |s| s["model"] = json!(model));
            })).child(self.model_options(&spec, state, "", window, cx));
        }
        let catalog = &self.data[cache][provider];
        if catalog.is_null() && self.ready() && !self.hover.models.busy() {
            let target = self.selected.clone();
            cx.defer_in(window, move |this, _, cx| {
                if this.page == CreationPage::Nodes && this.ready() && !this.jobs_visible() && this.selected == target
                    && this.data[cache][provider].is_null() && !this.hover.models.busy()
                    && find(&this.data["project"]["nodes"], &target).is_some_and(|n| n["settings"]["provider"] == provider && !n["assetId"].is_string()) {
                    this.request_models(provider, media, cx);
                }
            });
        }
        header = header.child(self.action("node-model-refresh", "↻", window, cx, move |this, cx| {
            this.picker.retire();
            this.data[cache][provider] = Value::Null;
            this.request_models(provider, media, cx);
        }).h(px(28.)).w(px(28.)).px_0().accessibility_label("刷新模型"));
        body = body.child(header);
        if let Some(error) = catalog["error"].as_str() { body = body.child(studio::caption(error, p)); }
        let mut choices = Vec::new();
        if self.picker.is_open(MODEL) {
            for (i, spec) in rows(&catalog["models"]).iter().enumerate() {
                if providers::output_kind(spec) != media { continue; }
                choices.push(choice(&i.to_string(), video::model_title(spec),
                    format!("{}  {}", label(&spec["family"]), video::model_details(spec))));
            }
        }
        let spec = &state["modelSpec"];
        let title = spec["name"].as_str().or(state["model"].as_str()).unwrap_or("选择模型");
        body = body.child(self.node_picker(MODEL, title, choices, window, cx, move |this, key, cx| {
            let Ok(i) = key.parse::<usize>() else { return };
            let spec = this.data[cache][provider]["models"][i].clone();
            if spec.is_object() {
                this.node_settings(cx, |s| {
                    if s["modelSpec"] != spec { *s = json!({"provider":provider,"model":spec["model"],"modelSpec":spec}); }
                });
            }
        }));
        if !spec.is_object() { return body; }
        let mut options = state.clone();
        options["director"] = json!({"assetIds":rows(&node["inputs"]).iter().map(|s| &self.data["nodeOutputs"][label(s)]).collect::<Vec<_>>()});
        let seconds = state["duration"].as_u64().map(|v| v.to_string()).unwrap_or_default();
        if video {
            let times = rows(&spec["durations"]);
            if !times.is_empty() {
                let mut choices = vec![choice("", "默认时长", "")];
                choices.extend(times.iter().map(|n| choice(&n.to_string(), format!("{n} 秒"), "")));
                let title = if seconds.is_empty() { "默认时长".to_owned() } else { format!("{seconds} 秒") };
                body = body.child(self.node_picker("node-time", &title, choices, window, cx, |this, key, cx| {
                    this.node_settings(cx, |s| if let Ok(seconds) = key.parse::<u64>() { s["duration"] = json!(seconds); }
                        else { s.as_object_mut().unwrap().remove("duration"); });
                }));
            }
            if spec["generateAudio"] == true {
                let sound = state["generateAudio"].as_bool();
                let title = match sound { Some(true) => "同步音频 · 开", Some(false) => "同步音频 · 关", None => "同步音频 · 默认" };
                body = body.child(self.action("node-audio-toggle", title, window, cx, move |this, cx| {
                    this.node_settings(cx, |s| match sound {
                        None => s["generateAudio"] = json!(true), Some(true) => s["generateAudio"] = json!(false),
                        Some(false) => { s.as_object_mut().unwrap().remove("generateAudio"); }
                    });
                }));
            }
        }
        body.child(self.model_options(spec, &options, &seconds, window, cx))
    }

    fn audio_controls(&self, node: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let count = rows(&node["inputs"]).len();
        let mut actions = style::actions();
        if count > 0 {
            let single = if count == 1 { "提取音频" } else { "混音" };
            for (join, title) in [(false, single), (true, "按顺序拼接")] {
                if count == 1 && join { continue; }
                actions = actions.child(self.action(format!("node-render-{join}"), title, window, cx, move |this, cx| {
                    this.send("nodes.audio", json!({"nodeId":this.selected,"join":join}), cx);
                }));
            }
            return actions.child(studio::caption("本机合成 WAV，视频取第一路声音。", self.palette));
        }
        for (mode, title) in [("music", "配乐"), ("tts", "配音"), ("sfx", "音效")] {
            let button = self.action(format!("node-{mode}"), title, window, cx, move |this, cx| {
                this.node_settings(cx, |s| s["mode"] = json!(mode));
            });
            actions = actions.child(studio::active(button, node["settings"]["mode"] == mode, self.palette, window, cx));
        }
        actions.child(self.action("node-arrange", "创建本地编排", window, cx, |this, cx| {
            this.board.audio = Some(this.selected.clone());
            this.flush_properties(cx);
        })).child(studio::caption("在生成任务中关联录好的音频，或连接有声素材直接合成。", self.palette))
    }

    pub(super) fn node_inspector(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let pane = style::settings_surface(p, cx).p_3().gap_2();
        let selected = self.node_list().iter().position(|n| id(n) == self.selected);
        let pane = motion::page("node-inspector", selected.map_or(0, |i| i + 1), pane, p, window, cx);
        let Some(index) = selected else {
            return pane.justify_center().gap_3().child(studio::heading("节点创作"))
                .child(studio::caption("选中节点，填写描述或指定素材。", p))
                .child(studio::caption("从右侧实心点拖到下一张卡片，按连线顺序传递输出。", p))
                .child(studio::caption("拖空白移动画布，滚轮缩放。", p));
        };
        let node = self.node_list()[index].clone();
        let mut head = style::actions().justify_between().flex_none().child(studio::heading(&title(&node, index)));
        let audio = kind(&node) == "audio";
        let pinned = node["assetId"].is_string();
        if !audio && !pinned { head = head.child(self.preview_button(window, cx)); }
        let mut form = video::pane_scroll("node-properties").track_scroll(&self.board.inspector).gap_3()
            .child(self.node_output(&node, window, cx)).child(self.node_inputs(&node, window, cx));
        if !pinned && (!audio || rows(&node["inputs"]).is_empty()) {
            let key = format!("node:{}", id(&node));
            let text = self.board.drafts.get(id(&node)).map_or_else(|| label(&node["prompt"]), String::as_str).to_owned();
            let name = if node["settings"]["mode"] == "tts" { "台词" } else { "创作描述" };
            form = form.child(self.body_field(&key, name, &text, window, cx).flex_none());
        }
        if audio && (!pinned || !rows(&node["inputs"]).is_empty()) {
            form = form.child(self.audio_controls(&node, window, cx).flex_none());
        } else if !audio && !pinned {
            form = form.child(self.node_model(&node, window, cx));
        }
        if let Some(job) = rows(&self.data["project"]["jobs"]).iter().rev().find(|j| j["nodeId"] == node["id"]) {
            let status = match label(&job["status"]) {
                "done" => "已入库", "failed" => "生成失败", "submitted" => "已提交", "unknown" => "待核对",
                "draft" => "待关联本机音频", _ => "查看任务",
            };
            let job_id = job["id"].clone();
            form = form.child(self.action("node-result", &format!("最近任务 · {status}  ›"), window, cx, move |this, _| {
                this.show_jobs(true);
                this.form["nodeJob"] = job_id.clone();
            }).flex_none());
        }
        let remove = self.action("node-remove", "删除节点", window, cx, Self::remove_node).text_size(px(14.));
        pane.child(head).child(form).child(style::actions().justify_end().flex_none().child(remove))
    }
}
