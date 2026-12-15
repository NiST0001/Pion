//! Image drafts and the project-wide generation inbox. Only the inbox submits work.
use super::*;
use crate::controls::StatusHint;
use pion_native_dev::row_band::RowBand;

mod confirmation;
mod redraft;

pub(super) fn toggle(list: &mut Value, item: &Value) {
    if let Some(items) = list.as_array_mut() {
        if let Some(i) = items.iter().position(|v| v == item) { items.remove(i); }
        else { items.push(item.clone()); }
    } else { *list = json!([item]); }
}

enum LookTarget {
    Image,
    Director { scope: String, single: bool },
    Cover(Value),
}

struct Look<'a> {
    title: String,
    reference: Value,
    entity: &'a Value,
    variant: Option<&'a Value>,
}

fn looks(project: &Value) -> Vec<Look<'_>> {
    let mut choices = Vec::new();
    for (i, entity) in rows(&project["entities"]).iter().enumerate() {
        let name = label(&entity["name"]);
        choices.push(Look { title: format!("#{} · @{name}", i + 1), reference: json!({"entityId":entity["id"]}),
            entity, variant: None });
        for (j, variant) in rows(&entity["variants"]).iter().enumerate() {
            choices.push(Look { title: format!("#{}/{} · @{name}·{}", i + 1, j + 1, label(&variant["name"])),
                reference: json!({"entityId":entity["id"],"variantId":variant["id"]}), entity, variant: Some(variant) });
        }
    }
    choices
}

fn focused_job<'a>(project: &'a Value, selected: &str) -> Option<&'a Value> {
    rows(&project["jobs"]).iter().find(|job| job["id"] == selected)
}

fn is_job_result(job: &Value, asset: &Value) -> bool {
    if job["outputId"].is_string() { asset["id"] == job["outputId"] }
    else { asset["jobId"] == job["id"] }
}

fn image_index(project: &Value, history: &[usize], selected: &str) -> Option<usize> {
    let assets = &project["assets"];
    if let Some(job) = focused_job(project, selected) {
        if job["status"] != "done" || job["input"]["kind"] != "image" { return None; }
        return history.iter().copied().find(|&i| is_job_result(job, &assets[i]));
    }
    history.iter().copied().find(|&i| assets[i]["id"] == selected).or_else(|| history.first().copied())
}

fn original_reference<'a>(job: &'a Value, index: usize, id: &Value, current: Option<&'a Value>) -> Option<&'a Value> {
    if let Some(list) = job["references"].as_array() {
        return list.get(index).filter(|a| &a["id"] == id).or_else(|| list.iter().find(|a| &a["id"] == id));
    }
    if job["status"] == "draft" && !confirmation::saved_draft(job) { current } else { None }
}

// An asset ID survives relinking. Never substitute a later version for a historical reference.
fn reference_thumbnail<'a>(original: &'a Value, current: Option<&'a Value>, draft: bool) -> Option<&'a str> {
    let current = current?;
    if current["path"] != original["path"] { return None; }
    if original["updatedAt"].is_number() && current["updatedAt"] != original["updatedAt"] { return None; }
    if draft || original["updatedAt"].is_number() { current["thumbnail"].as_str() }
    else { original["thumbnail"].as_str() }
}

fn mode_title(mode: &str) -> &str {
    match mode {
        "t2i" => "文生图", "i2i" => "参考图编辑", "t2v" => "文生视频", "m2v" => "多模态参考视频",
        "references" => "多帧参考", "animatic" => "分镜预演",
        "music" => "配乐", "tts" => "配音", "sfx" => "音效草案", other => other,
    }
}

fn media_title(kind: &str) -> &str {
    match kind { "image" => "图像", "video" => "视频", "audio" => "音频", other => other }
}

fn requested(job: &Value) -> String {
    let input = &job["input"];
    let codex = input["provider"] == "codex";
    let mode = job["remote"]["mode"].as_str().unwrap_or_else(|| {
        let refs = !rows(&input["assetIds"]).is_empty();
        match label(&input["kind"]) {
            "image" => if refs { "i2i" } else { "t2i" },
            "video" => if refs { "m2v" } else { "t2v" },
            _ => label(&input["mode"]),
        }
    });
    let service = match label(&input["provider"]) { "codex" => "Codex", "dreamina" => "即梦", other => other };
    let mut parts = vec![service.to_owned()];
    if !mode.is_empty() { parts.push(mode_title(mode).to_owned()); }
    if matches!(mode, "tts" | "sfx") {
        if let Some(n) = input["duration"].as_f64() { parts.push(format!("本地编排 {n} 秒")); }
        if mode == "sfx" { return parts.join(" · "); }
        parts.push(format!("音色 {}", input["voice"].as_str().unwrap_or("未指定")));
        parts.push("只发送台词和音色，实际时长由即梦决定".to_owned());
    } else {
        if let Some(model) = job["remote"]["model"].as_str().or(input["model"].as_str()) {
            let name = match job["remote"]["requestedModel"].as_str() {
                Some(alias) if alias != model => format!("{alias} → {model}"),
                _ => model.to_owned(),
            };
            parts.push(format!("请求模型 {name}"));
        } else if job["status"] == "draft" && !codex {
            parts.push("询价时匹配唯一模型".to_owned());
        }
        let options = if codex { [("size", "尺寸"), ("quality", "质量")] }
            else { [("ratio", "比例"), ("resolution", "分辨率")] };
        for (key, title) in options {
            if let Some(value) = input[key].as_str() { parts.push(format!("{title} {value}")); }
        }
        if !codex && let Some(n) = input["duration"].as_f64() { parts.push(format!("请求时长 {n} 秒")); }
        else if input["kind"] != "image" { parts.push("未指定请求时长".into()); }
    }
    parts.join(" · ")
}

impl CreationPanel {
    pub(super) fn images_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        for (key, default) in [("provider", "codex"), ("codexModel", "gpt-image-2"), ("quality", "auto")] {
            if self.form[key].is_null() { self.form[key] = json!(default); }
        }
        let prompt = label(&self.form["image"]["prompt"]).to_owned();
        let mut editor = style::settings_card("图像创作", "", p, cx)
            .child(self.directory_kinds("provider", &[("codex", "Codex"), ("dreamina", "即梦")], window, cx))
            .child(self.body_field("image.prompt", "画面描述 · 可输入 @名称 或 @名称·变体", &prompt, window, cx));
        if self.form["provider"] == "codex" {
            let size = self.form["image"]["size"].as_str().unwrap_or("auto").to_owned();
            editor = editor.child(self.directory_kinds("codexModel",
                &[("gpt-image-2", "gpt-image-2"), ("gpt-image-2.5-flare", "2.5 Flare · 实验"),
                    ("gpt-image-2.5-sunburst", "2.5 Sunburst · 实验")], window, cx))
                .child(self.directory_kinds("quality", &[("auto", "自动质量"), ("low", "低"),
                    ("medium", "中"), ("high", "高")], window, cx))
                .child(self.field("image.size", "请求尺寸 · auto 或 宽x高", &size, window, cx))
                .child(style::settings_hint("最多 5 张 PNG / JPEG。模型、尺寸和质量为请求值，实际模型版本未知。", p));
        } else {
            let mut params = style::actions();
            for (key, title) in [("model", "即梦模型"), ("ratio", "画面比例"), ("resolution", "分辨率")] {
                let initial = label(&self.form["image"][key]).to_owned();
                params = params.child(self.field(&format!("image.{key}"), title, &initial, window, cx)
                    .w(px(190.)).flex_grow(1.));
            }
            editor = editor.child(params);
        }
        editor = editor.child(self.image_references(window, cx))
            .child(style::actions().child(self.action("image-prepare", "按当前内容新建草案", window, cx, |this, cx| {
                this.prepare_draft(this.image_input(cx), cx);
            })).child(self.action("image-reset", "重置图像草稿", window, cx, |this, _| this.reset_image_editor())))
            .child(style::settings_hint("仅在本机建稿，保留原卡和历史。上传、询价或生成需另行确认。", p));
        let page = div().w_full().min_w_0().flex().flex_col().gap_3();
        let jobs = self.jobs_view(window, cx);
        let history = self.image_history(window, cx);
        if focused_job(&self.data["project"], &self.selected).is_some() {
            page.child(jobs).child(history).child(editor)
        } else { page.child(editor).child(jobs).child(history) }
    }

    pub(super) fn park_image_draft(&mut self) {
        let Some(id) = self.data["project"]["id"].as_str() else { return };
        let mut values = json!({});
        for key in ["image", "provider", "quality", "codexModel", "compareImage"] {
            values[key] = self.form[key].take();
        }
        let mut fields = std::mem::take(&mut self.fields);
        fields.retain(|key, _| key.starts_with("image."));
        self.image_drafts.insert(id.to_owned(), ImageDraft {
            values, fields, prompt: self.bodies.remove("image.prompt"), selected: std::mem::take(&mut self.selected),
        });
    }

    fn reset_image_editor(&mut self) {
        for key in ["image", "provider", "quality", "codexModel"] { self.form[key] = Value::Null; }
        self.fields.retain(|key, _| !key.starts_with("image."));
        self.bodies.remove("image.prompt");
    }

    fn exit_job_focus(&mut self) {
        let project = &self.data["project"];
        if let Some(job) = focused_job(project, &self.selected) {
            self.selected = rows(&project["assets"]).iter().find(|a| a["kind"] == "image" && is_job_result(job, a))
                .map(|a| label(&a["id"]).to_owned()).unwrap_or_default();
            self.scroll.set_offset(Default::default());
        }
    }

    fn image_input(&self, cx: &App) -> Value {
        let form = &self.form["image"];
        let provider = &self.form["provider"];
        let mut input = json!({"kind":"image", "provider":provider, "prompt":self.value("image.prompt", cx),
            "assetIds":rows(&form["assetIds"]), "entities":rows(&form["entities"])});
        if provider == "codex" {
            input["model"] = self.form["codexModel"].clone();
            input["quality"] = self.form["quality"].clone();
            input["size"] = json!(self.value("image.size", cx).trim());
        } else {
            for key in ["model", "ratio", "resolution"] {
                let text = self.value(&format!("image.{key}"), cx);
                if !text.trim().is_empty() { input[key] = json!(text.trim()); }
            }
        }
        input
    }

    fn image_references(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let image = &self.form["image"];
        let project = &self.data["project"];
        let ids = rows(&image["assetIds"]);
        let entities = rows(&image["entities"]);
        let mut controls = style::actions();
        for (key, title, count) in [("pickImages", "参考图", ids.len()), ("pickLooks", "引用实体", entities.len())] {
            let open = image[key] == true;
            let text = format!("{} {title} · {count}", if open { "收起" } else { "选择" });
            controls = controls.child(self.action(format!("image-{key}"), &text, window, cx,
                move |this, _| this.form["image"][key] = json!(!open)).selected(open));
        }
        let mut body = div().flex().flex_col().gap_2().child(controls);
        if image["pickImages"] == true || !ids.is_empty() {
            let items = rows(&project["assets"]).iter().enumerate().filter_map(|(i, a)|
                (a["kind"] == "image" && (image["pickImages"] == true || ids.contains(&a["id"]))).then_some(i)).collect();
            body = body.child(self.image_grid(items, None, cx));
            for id in ids.iter().filter(|id| !rows(&project["assets"]).iter().any(|a| a["id"] == **id && a["kind"] == "image")) {
                let id = id.clone();
                body = body.child(self.action(format!("image-missing-{id}"), &format!("移除缺失的参考图 · {}", label(&id)),
                    window, cx, move |this, _| toggle(&mut this.form["image"]["assetIds"], &id)));
            }
            body = body.child(style::actions()
                .child(self.action("image-assets", "打开素材库", window, cx, |this, cx| this.show(CreationPage::Assets, cx)))
                .child(style::settings_hint("留空时自动引用实体图片，手选后仅使用所选图片。", self.palette)));
        }
        if image["pickLooks"] == true || !entities.is_empty() {
            body = body.child(self.look_picker(None, false, image["pickLooks"] == true, "", window, cx))
                .child(self.action("image-entities", "管理实体", window, cx, |this, cx| this.show(CreationPage::Entities, cx)));
        }
        body
    }

    pub(super) fn look_picker(&self, owner: Option<&str>, single: bool, open: bool, query: &str,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        let draft = owner.map_or(&self.form["image"], |key| &self.form[key]["draft"]);
        let selected = if single { draft.get("entity").filter(|v| v.is_object()).map(std::slice::from_ref).unwrap_or_default() }
            else { rows(&draft["entities"]) };
        let mut body = div().flex().flex_col().gap_1().min_w_0();
        if !open && selected.is_empty() { return body; }
        let all = looks(&self.data["project"]);
        let mut buttons = style::actions().gap_1();
        for (i, item) in selected.iter().enumerate() {
            if let Some(look) = all.iter().find(|look| &look.reference == item) {
                body = body.child(self.look_summary(look.entity, look.variant, &format!("{}. {}", i + 1, look.title)));
            } else {
                let item = item.clone();
                let key = owner.map(str::to_owned);
                buttons = buttons.child(self.action(format!("{owner:?}missing-{item}"), "移除失效引用", window, cx, move |this, _| {
                    let draft = match &key { Some(key) => &mut this.form[key]["draft"], None => &mut this.form["image"] };
                    if single { draft["entity"] = Value::Null; } else { toggle(&mut draft["entities"], &item); }
                }));
            }
        }
        let mut found = false;
        for mut look in all {
            let checked = selected.contains(&look.reference);
            if !checked && !open { continue; }
            let voice = look.variant.and_then(|v| v["voice"].as_str()).unwrap_or_else(|| label(&look.entity["voice"]));
            if !voice.is_empty() { look.title.push_str(&format!(" · {voice}")); }
            if !checked && !look.title.to_lowercase().contains(query) { continue; }
            found = true;
            let target = owner.map_or(LookTarget::Image, |scope| LookTarget::Director { scope: scope.to_owned(), single });
            buttons = buttons.child(self.look_action(look, target, checked, window, cx));
        }
        if !found && open { body = body.child(style::settings_hint("暂无匹配实体。", self.palette)); }
        body.child(buttons)
    }

    fn look_action(&self, look: Look<'_>, target: LookTarget, selected: bool,
        window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let reference = look.reference;
        let title = if selected { format!("✓ {}", look.title) } else { look.title };
        let mut hint = format!("{title}\n实体：{}", label(&reference["entityId"]));
        if let Some(id) = reference["variantId"].as_str() { hint.push_str(&format!("\n变体：{id}")); }
        let hint = gpui::SharedString::from(hint);
        let forced = self.palette == NativePalette::Contrast;
        let key = match &target {
            LookTarget::Image => "image",
            LookTarget::Director { scope, .. } => scope,
            LookTarget::Cover(_) => "cover",
        };
        self.action(format!("{key}look-{reference}"), &title, window, cx, move |this, cx| match &target {
            LookTarget::Cover(output) => this.attach_image(&reference, output, cx),
            LookTarget::Image => toggle(&mut this.form["image"]["entities"], &reference),
            LookTarget::Director { scope, single } => {
                let draft = &mut this.form[scope]["draft"];
                if *single { draft["entity"] = if selected { Value::Null } else { reference.clone() }; }
                else { toggle(&mut draft["entities"], &reference); }
            }
        }).selected(selected).when(selected, |b| b.underline()).accessibility_label(hint.to_string())
            .tooltip(move |_, cx| cx.new(|_| StatusHint(hint.clone(), forced)).into()).into_any_element()
    }

    fn image_grid(&self, items: Vec<usize>, current: Option<String>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let owner = cx.weak_entity();
        RowBand::squares(items.len(), 156., 10., move |visible, grid, window, cx| {
            owner.update(cx, |view, cx| {
                visible.map(|i| {
                    let asset = &view.data["project"]["assets"][items[i]];
                    let mark = if let Some(current) = &current {
                        if asset["id"] == view.form["compareImage"] { "对照".to_owned() }
                        else if label(&asset["id"]) == current.as_str() { "✓".to_owned() } else { String::new() }
                    } else {
                        rows(&view.form["image"]["assetIds"]).iter().position(|id| id == &asset["id"])
                            .map_or_else(String::new, |n| format!("✓ {}", n + 1))
                    };
                    let title = format!("{mark} #{} · {}", items[i] + 1, label(&asset["name"]));
                    view.image_tile(asset, current.as_deref(), &title, !mark.is_empty(), grid.bounds(i).size.width.as_f32(), window, cx)
                }).collect()
            }).unwrap_or_default()
        })
    }

    fn image_tile(&self, asset: &Value, current: Option<&str>, title: &str, selected: bool, side: f32,
        window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = self.palette;
        let history = current.is_some();
        let swap = current.filter(|s| !s.is_empty() && asset["id"] == self.form["compareImage"]).map(str::to_owned);
        let enabled = self.ready();
        let asset_id = label(&asset["id"]).to_owned();
        let id = ElementId::from(format!("image-tile-{history}-{asset_id}"));
        let button = style::selection_card(Button::new(id.clone()).disabled(!enabled)
            .when(enabled, |b| b.cursor_pointer()).focus_visible(|s| s.underline())
            .accessibility_label(format!("{title} · {}", label(&asset["path"]))), selected, p)
            .overflow_hidden().gap_1()
            .child(self.thumb(label(&asset["thumbnail"]), (side - 24.).max(1.), (side - 52.).max(1.)))
            .child(div().w_full().text_left().truncate().text_size(px(16.))
                .text_color(rgb(if selected { p.selection_ink() } else { p.colors().text }))
                .child(title.to_owned()));
        style::selection_feedback(button, id, self.wire.scope().epoch, enabled, 15., p, window, cx)
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.ready() { return; }
                if history {
                    if let Some(swap) = &swap { this.form["compareImage"] = json!(swap); }
                    this.form["attachImage"] = Value::Null;
                    this.selected = asset_id.clone();
                } else { toggle(&mut this.form["image"]["assetIds"], &json!(asset_id)); }
                cx.stop_propagation();
                cx.notify();
            })).with_images().into_any_element()
    }

    fn image_history(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let project = &self.data["project"];
        let assets = rows(&project["assets"]);
        let jobs = rows(&project["jobs"]);
        let mut history: Vec<_> = assets.iter().enumerate().filter_map(|(i, a)| (a["kind"] == "image").then_some(i)).collect();
        history.sort_by_key(|&i| std::cmp::Reverse(assets[i]["updatedAt"].as_u64()));
        let Some(index) = image_index(project, &history, &self.selected) else {
            if history.is_empty() { return div(); }
            return style::settings_card("其他图像", "", self.palette, cx).child(self.image_grid(history, Some(String::new()), cx));
        };
        let materials: BTreeMap<_, _> = assets.iter().map(|a| (label(&a["id"]), a)).collect();
        let entities = looks(project);
        let selected = &assets[index];
        let pinned = history.iter().copied().find(|&i| assets[i]["id"] == self.form["compareImage"]);
        let grid = self.image_grid(history, Some(label(&selected["id"]).to_owned()), cx);
        let mut comparison = div().flex().flex_wrap().gap_3();
        for i in std::iter::once(index).chain(pinned.filter(|&i| i != index)) {
            let asset = &assets[i];
            let role = if i == index { "当前" } else { "对照" };
            let mut detail = div().w(px(330.)).min_w_0().flex_grow(1.).flex().flex_col().gap_1()
                .child(self.thumb(label(&asset["thumbnail"]), 320., 250.).max_w_full())
                .child(format!("{role} · #{} · {}", i + 1, label(&asset["name"])))
                .child(style::settings_hint(label(&asset["path"]), self.palette));
            if let (Some(w), Some(h)) = (asset["width"].as_u64(), asset["height"].as_u64()) {
                detail = detail.child(format!("已保存 {w} × {h}"));
            }
            if let Some(record) = jobs.iter().find(|j| j["status"] == "done" && j["input"]["kind"] == "image" && is_job_result(j, asset)) {
                detail = detail.child(format!("发起人：{}", confirmation::origin(record)))
                    .child(style::settings_hint(&requested(record), self.palette))
                    .child(label(&record["input"]["prompt"]).to_owned())
                    .child(self.job_references(record, &materials, &entities))
                    .child(self.reuse_image(record, "result", window, cx));
            }
            comparison = comparison.child(detail);
        }
        let output = selected["id"].clone();
        let is_reference = rows(&self.form["image"]["assetIds"]).contains(&output);
        let pin = pinned.is_some();
        let attach = self.form["attachImage"] == true;
        let mut actions = style::actions().child(self.action("image-compare", if pin { "结束对比" } else { "固定为对照" },
            window, cx, move |this, _| this.form["compareImage"] = if pin { Value::Null } else { output.clone() }));
        let output = selected["id"].clone();
        actions = actions.child(self.action("image-reference", if is_reference { "移出参考图" } else { "用作参考图" },
            window, cx, move |this, _| toggle(&mut this.form["image"]["assetIds"], &output)))
            .child(self.action("image-attach", "设为实体参考", window, cx,
                move |this, _| this.form["attachImage"] = json!(!attach)).selected(attach));
        let mut card = style::settings_card("图像与生成记录", "", self.palette, cx)
            .when(pinned == Some(index), |card| card.child("已固定对照图。请选择另一张图片。"))
            .child(comparison).child(actions).child(self.frame_destinations("image-result", &selected["id"], window, cx));
        if attach {
            let mut choices = style::actions();
            if rows(&project["entities"]).is_empty() {
                choices = choices.child(self.action("image-add-entity", "前往新建实体", window, cx,
                    |this, cx| this.show(CreationPage::Entities, cx)));
            }
            for look in entities {
                choices = choices.child(self.look_action(look, LookTarget::Cover(selected["id"].clone()), false, window, cx));
            }
            card = card.child(choices);
        }
        card.child(self.transfer_row(json!({"assetIds":[selected["id"]]}), window, cx)).child(grid)
    }

    fn reuse_image(&self, job: &Value, source: &str, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let id = label(&job["id"]).to_owned();
        let mut actions = style::actions();
        if !rows(&job["input"]["entities"]).is_empty() {
            let refs = job["input"]["entities"].clone();
            actions = actions.child(self.action(format!("reuse-looks-{source}-{id}"), "加入这些实体", window, cx, move |this, _| {
                let selected = &mut this.form["image"]["entities"];
                for reference in rows(&refs) {
                    if !rows(selected).contains(reference) { toggle(selected, reference); }
                }
                this.exit_job_focus();
                this.scroll.set_offset(Default::default());
            }));
        }
        actions.child(self.action(format!("reuse-image-{source}-{id}"), "载入图像编辑器", window, cx, move |this, _| {
            let Some(job) = focused_job(&this.data["project"], &id) else { return; };
            let input = job["input"].clone();
            this.exit_job_focus();
            this.reset_image_editor();
            this.form["provider"] = input["provider"].clone();
            this.form["quality"] = input["quality"].clone();
            for key in ["prompt", "assetIds", "entities", "size", "resolution", "ratio"] {
                this.form["image"][key] = input[key].clone();
            }
            if input["provider"] == "codex" { this.form["codexModel"] = input["model"].clone(); }
            else { this.form["image"]["model"] = input["model"].clone(); }
            this.scroll.set_offset(Default::default());
        }))
    }

    fn attach_image(&mut self, look: &Value, output: &Value, cx: &mut Context<Self>) {
        let Some(mut entity) = rows(&self.data["project"]["entities"]).iter()
            .find(|e| e["id"] == look["entityId"]).cloned() else { return; };
        let mut ids = rows(&entity["assetIds"]).to_vec();
        let target = if let Some(id) = look["variantId"].as_str() {
            let Some(variant) = entity["variants"].as_array_mut().and_then(|variants|
                variants.iter_mut().find(|v| v["id"] == id)) else { return; };
            if variant["assetIds"].is_array() { ids = rows(&variant["assetIds"]).to_vec(); }
            variant
        } else { &mut entity };
        if !ids.contains(output) { ids.push(output.clone()); }
        target["assetIds"] = Value::Array(ids);
        self.send("entities.save", json!({"entity":entity}), cx);
    }
}

// Keep upload, direct submission and payment separate, even for a mixed project inbox.
fn stage(job: &Value) -> &'static str {
    match label(&job["status"]) {
        "draft" if job["input"]["kind"] == "audio" && job["input"]["mode"] == "sfx" => "local",
        "draft" if job["input"]["provider"] == "dreamina" => "upload",
        "draft" => "submit",
        "quoted" => "pay",
        "submitted" if job["input"]["provider"] == "dreamina" && ["projectId", "submitId", "resourceId"].iter()
            .all(|&key| !label(&job["remote"][key]).is_empty()) => match label(&job["input"]["kind"]) {
                "image" => "retrieve", "video" | "audio" => "attach", _ => "query",
            },
        "submitted" | "unknown" => "query",
        _ => "history",
    }
}

impl CreationPanel {
    fn provider_controls(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let services = &self.data["providers"];
        let mut controls = style::actions().child(self.action("creation-check-services", "检查服务能力", window, cx,
            |this, cx| this.send("providers", json!({}), cx)));
        if !services.is_object() { return controls; }
        controls = controls.child(self.action("creation-hide-services", "收起结果", window, cx,
            |this, _| this.data["providers"] = Value::Null));
        let codex = &services["codex"];
        let models = rows(&codex["models"]).iter().map(|m| {
            let mark = if m["experimental"] == true { "（实验）" } else if m["id"] == codex["defaultModel"] { "（默认）" } else { "" };
            format!("{}{mark}", label(&m["id"]))
        }).collect::<Vec<_>>().join("、");
        let quality = rows(&codex["qualities"]).iter().map(label).collect::<Vec<_>>().join(" / ");
        let size = &codex["size"];
        let refs = &codex["references"];
        let mut card = style::settings_surface(p, cx).child(controls)
            .child(style::settings_hint("本机请求选项和即梦 CLI 规格。未联网核对登录、模型目录、权益或额度。", p))
            .child(style::settings_row("Codex Images", &models, p))
            .child(format!("描述上限 {} 字符 · 质量 {quality} · 尺寸 auto 或宽x高，边长为 {} 的倍数，最长 {} px，至多 {} 像素，长宽比上限 {}:1。",
                codex["maxPromptLength"], size["step"], size["maxEdge"], size["maxPixels"], size["maxRatio"]))
            .child(format!("参考图至多 {} 张 PNG / JPEG，单张 {} MiB，合计 {} MiB、{} 像素。", refs["maxCount"],
                refs["maxBytes"].as_u64().unwrap_or_default() >> 20, refs["totalBytes"].as_u64().unwrap_or_default() >> 20,
                refs["totalPixels"]))
            .child(style::settings_hint(label(&codex["notice"]), p));
        let dream = &services["dreamina"];
        if let Some(error) = dream["error"].as_str() { return card.child(style::settings_row("即梦", error, p)); }
        let version = format!("即梦 CLI {} {}", label(&dream["version"]), label(&dream["distribution"]));
        let features = [("upload", "上传"), ("quote", "询价"), ("submit", "积分确认与提交"), ("status", "查询原任务")]
            .into_iter().filter_map(|(key, name)| (dream[key] == true).then_some(name))
            .chain((!rows(&dream["download"]).is_empty()).then_some("下载原图")).collect::<Vec<_>>().join("、");
        card = card.child(style::settings_row(&version, &features, p));
        for kind in ["image", "video", "audio"] {
            let title = media_title(kind);
            let modes = rows(&dream["modes"][kind]).iter().map(|v| mode_title(label(v))).collect::<Vec<_>>().join("、");
            let flags = rows(&dream["parameters"][kind]).iter().map(|v| match label(v) {
                "ratio" => "比例", "resolution" => "分辨率", "duration" => "时长", "count" => "数量（固定 1 份）", other => other,
            }).collect::<Vec<_>>().join("、");
            let mut detail = if modes.is_empty() { "当前版本无可用模式".to_owned() } else { modes };
            if !flags.is_empty() { detail.push_str(&format!(" · 候选参数：{flags}")); }
            card = card.child(format!("{title}：{detail}"));
        }
        card.child(style::settings_hint(label(&dream["notice"]), p))
    }

    fn attachment_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) -> BTreeMap<String, Div> {
        let ids: Vec<_> = rows(&self.data["project"]["jobs"]).iter().filter(|job| stage(job) == "attach")
            .map(|job| label(&job["id"]).to_owned()).collect();
        ids.into_iter().map(|id| {
            let key = format!("creation-original-{id}");
            let path = self.field(&key, "本机原件的完整路径", "", window, cx).flex_1().min_w(px(200.));
            let action = self.action(format!("creation-attach-{id}"), "关联已导出的原件", window, cx, {
                let id = id.clone();
                move |this, cx| {
                    let path = this.value(&key, cx);
                    this.form["showJobHistory"] = json!(true);
                    this.send("generate.attach", json!({"id":id,"path":path}), cx);
                }
            });
            (id, style::actions().items_end().child(path).child(action))
        }).collect()
    }

    fn job_references(&self, job: &Value, assets: &BTreeMap<&str, &Value>, entities: &[Look<'_>]) -> Div {
        let input = &job["input"];
        let mut body = div().min_w_0().flex().flex_col().gap_1();
        for reference in rows(&input["entities"]) {
            if let Some(look) = entities.iter().find(|look| &look.reference == reference) {
                body = body.child(format!("引用实体（现名）：{}", look.title));
            } else { body = body.child(format!("实体已移除 · {reference}")); }
        }
        let ids = rows(&input["assetIds"]);
        let title = match stage(job) {
            "upload" if confirmation::saved_draft(job) => "已保存到画布 · 本步只重新询价",
            "upload" | "submit" => "将上传的原件（含元数据）",
            "pay" => "已上传的原件 · 本步无需再传",
            _ => "参考原件",
        };
        let media = if input["mode"] == "animatic" { "首项为分镜视频 · 共 " } else { "" };
        if !ids.is_empty() || matches!(stage(job), "upload" | "submit" | "pay") {
            body = body.child(format!("{title} · {media}{} 项", ids.len()));
        }
        for (index, id) in ids.iter().enumerate() {
            let mut line = style::actions().child(format!("{}.", index + 1));
            let current = assets.get(label(id)).copied();
            if let Some(asset) = original_reference(job, index, id, current) {
                if let Some(path) = reference_thumbnail(asset, current, job["status"] == "draft") {
                    line = line.child(self.thumb(path, 72., 52.));
                }
                line = line.child(div().min_w_0().flex_1().child(confirmation::original_details(asset)));
                match current {
                    Some(a) if a["path"] != asset["path"] => line = line.child("已重新关联 · 复用时使用当前素材"),
                    None => line = line.child("原素材已移除"),
                    _ => {}
                }
            } else { line = line.child(format!("缺少原件快照 · {}", label(id))); }
            body = body.child(line);
        }
        body
    }

    pub(super) fn jobs_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut attachments = self.attachment_controls(window, cx);
        let project = &self.data["project"];
        let focus = focused_job(project, &self.selected);
        let jobs = focus.map_or(rows(&project["jobs"]), std::slice::from_ref);
        let p = self.palette;
        let mut inbox = div().w_full().min_w_0().flex().flex_col().gap_3();
        if let Some(job) = focus {
            inbox = inbox.child(style::actions().child(format!("当前任务 · {}", label(&job["id"])))
                .child(self.action("creation-jobs-all", "查看全部任务", window, cx, |this, _| {
                    this.exit_job_focus();
                })));
        }
        inbox = inbox.child(self.provider_controls(window, cx));
        if jobs.is_empty() { return inbox; }
        if jobs.iter().any(|job| matches!(label(&job["status"]), "draft" | "quoted")) {
            inbox = inbox.child(style::settings_hint("确认只使用卡片上的内容。编辑后请另建草案，原卡和报价仍归原任务。新建只保存到本机。", p));
        }
        let assets: BTreeMap<_, _> = rows(&project["assets"]).iter().map(|a| (label(&a["id"]), a)).collect();
        let entities = looks(project);
        for (step, title, detail) in [
            ("upload", "即梦 · 第 1 步 · 询价", "确认后发送描述和所列原件，保存画布并询价。已有画布草稿只重新询价。取消仅移除本地草案，已上传内容保留。"),
            ("submit", "Codex · 待提交生成", "一次确认后直接发送描述和所列原件。实际模型版本未报告，失败或中止也可能消耗额度。"),
            ("pay", "即梦 · 第 2 步 · 确认费用", "按各项积分上限分别提交，报价变化需重新确认。实际扣费以即梦为准。取消仅移除本地草案，已上传内容保留。"),
            ("query", "已提交或结果待核实", "即梦查询原提交，Codex 仅检查本地 PNG。"),
            ("retrieve", "原图已就绪", "从即梦取回原图并保存到本工程。"),
            ("attach", "待关联即梦原件", "请核对画布和资源，填写对应的导出文件。关联时检查媒体类型并复制到本工程；已另选版本的轨道保留当前选择。"),
            ("local", "本地音效草案", "即梦暂未接入独立音效生成，可在素材库导入音效。"),
            ("history", "任务记录", ""),
        ] {
            let mut group: Vec<_> = jobs.iter().filter(|j| stage(j) == step).collect();
            if group.is_empty() { continue; }
            group.sort_by_key(|j| std::cmp::Reverse(j["createdAt"].as_u64()));
            let mut card = style::settings_card(&format!("{} · {title} · {}", label(&project["name"]), group.len()), detail, p, cx);
            if step == "history" && focus.is_none() {
                let expanded = self.form["showJobHistory"] == true;
                card = card.child(self.action("creation-job-history", if expanded { "收起记录" } else { "查看记录" },
                    window, cx, move |this, _| this.form["showJobHistory"] = json!(!expanded)));
                if !expanded { group.retain(|job| job["status"] == "failed" || job["error"].is_string()); }
            }
            let batch = !matches!(step, "history" | "attach") && group.len() > 1;
            let picks = rows(&self.form["jobBatch"][step]);
            let chosen = if batch { confirmation::selection(&group, picks) } else { Vec::new() };
            if batch {
                let all = chosen.len() == group.len();
                let ids: Vec<_> = group.iter().map(|j| j["id"].clone()).collect();
                card = card.child(style::actions().child(self.action(format!("creation-batch-all-{step}"),
                    if all { "取消全选" } else { "全选本组" }, window, cx, move |this, _| {
                        this.form["jobBatch"][step] = if all { json!([]) } else { json!(ids) };
                    })).child(format!("已选 {} / {} 项", chosen.len(), group.len())));
            }
            for (i, &job) in group.iter().enumerate() {
                let id = job["id"].clone();
                let input = &job["input"];
                let kind = media_title(label(&input["kind"]));
                let state = match label(&job["status"]) {
                    "draft" => "草案", "quoted" => "已报价", "unknown" => "结果未知",
                    "submitted" if matches!(step, "attach" | "retrieve") => "资源已就绪",
                    "submitted" => "已受理",
                    "done" if job["remote"]["delivery"] == "manual" => "已手动关联原件",
                    "done" => "已完成", "failed" => "失败", v => v,
                };
                let heading = format!("{}. {kind} · {state} · 发起人：{}", i + 1, confirmation::origin(job));
                let mut header = style::settings_row(&heading, &requested(job), p);
                if batch {
                    let selected = picks.contains(&id);
                    let key = id.clone();
                    header = header.child(self.action(format!("creation-batch-{step}-{id}"),
                        if selected { "✓ 已选" } else { "选择此项" }, window, cx,
                        move |this, _| toggle(&mut this.form["jobBatch"][step], &key)).selected(selected));
                }
                let prompt_kind = if input["mode"] == "tts" { "台词" } else { "描述" };
                let mut item = div().min_w_0().flex().flex_col().gap_2().child(header)
                    .child(format!("{prompt_kind}：{}", label(&input["prompt"])));
                if let Some(sheet) = input["cueSheet"].as_str() {
                    item = item.child(style::settings_hint(&format!("本地时间表（仅供编排）\n{sheet}"), p));
                }
                let seq = input["sequenceId"].as_str().and_then(|key| rows(&project["sequences"]).iter().find(|s| s["id"] == key));
                let track = seq.and_then(|s| rows(&s["tracks"]).iter().find(|t| t["id"] == input["trackId"]));
                if let Some(sequence) = input["sequenceId"].as_str() {
                    let name = seq.and_then(|s| s["name"].as_str()).unwrap_or(sequence);
                    let lane = track.and_then(|t| t["name"].as_str()).unwrap_or_else(|| label(&input["trackId"]));
                    item = item.child(format!("{name} / {lane}"));
                    if input["kind"] == "video" { item = item.child(style::settings_hint("整轨提交一项；切镜与关键帧时刻仅作文字引导。", p)); }
                }
                if step == "submit" { item = item.child(format!("保存到：assets/{}.png", label(&id))); }
                if step == "upload" && input["kind"] != "image" {
                    item = item.child(style::settings_hint("生成后需从即梦画布导出，再在原任务中关联文件。", p));
                }
                item = item.child(self.job_references(job, &assets, &entities));
                if let Some(cost) = confirmation::cost(job) { item = item.child(cost); }
                if let Some(url) = job["remote"]["canvasUrl"].as_str() { item = item.child(format!("画布：{url}")); }
                if let Some(resource) = job["remote"]["resourceId"].as_str() {
                    item = item.child(format!("节点 {} · 资源 {resource}", label(&job["remote"]["nodeId"])));
                } else if step == "query" && let Some(submit) = job["remote"]["submitId"].as_str() {
                    item = item.child(format!("原提交：{submit}"));
                }
                if let Some(error) = job["error"].as_str() {
                    item = item.child(error.replace("请取消原卡片，重新创建生成草案", "请另建草案，原卡可保留。"));
                }
                let output = if let Some(id) = job["outputId"].as_str() { assets.get(id).copied() }
                    else if job["status"] == "done" { assets.values().copied().find(|a| is_job_result(job, a)) }
                    else { None };
                if let Some(asset) = output {
                    item = item.child(format!("本地结果：{}", confirmation::original_details(asset)));
                    if let Some(note) = redraft::duration_difference(input, asset) {
                        item = item.child(note);
                    }
                    if asset["kind"] == "audio" {
                        item = item.child(self.audio_review(job, asset, track, window, cx));
                    }
                } else if focus.is_some() && input["kind"] == "image" {
                    item = item.child("此任务暂无本地图像结果。");
                }
                if let Some(controls) = attachments.remove(label(&id)) {
                    item = item.child(controls);
                }
                if matches!(job["status"].as_str(), Some("draft" | "quoted" | "done" | "failed")) {
                    item = item.child(self.redraft_row(job, track, window, cx));
                }
                if input["kind"] == "image" && self.page == CreationPage::Images {
                    let mut actions = self.reuse_image(job, "job", window, cx);
                    if focus.is_none() {
                        let job_id = label(&job["id"]).to_owned();
                        actions = actions.child(self.action(format!("image-focus-{job_id}"), "查看此任务", window, cx,
                            move |this, _| {
                                this.selected = job_id.clone();
                                this.scroll.set_offset(Default::default());
                            }));
                    }
                    item = item.child(actions);
                }
                card = card.child(item);
            }
            let chosen = if batch { &chosen } else { &group };
            if !chosen.is_empty() && !matches!(step, "history" | "attach") {
                if batch { card = card.child(confirmation::summary(step, chosen)); }
                card = card.child(self.job_actions(step, chosen, window, cx));
            }
            inbox = inbox.child(card);
        }
        inbox
    }

    fn job_actions(&self, step: &str, jobs: &[&Value], window: &mut Window, cx: &mut Context<Self>) -> Div {
        let title = match step {
            "upload" if jobs.iter().all(|j| confirmation::saved_draft(j)) => "重新询价",
            "upload" if jobs.iter().all(|j| confirmation::upload_count(j) == 0) => "确认发送描述并询价",
            "upload" => "确认上传并询价", "submit" => "确认提交生成", "pay" => "确认费用并提交",
            "retrieve" => "确认取回原图", _ => "核对原任务",
        };
        let ids: Vec<_> = jobs.iter().map(|j| &j["id"]).collect();
        let prefix = if jobs.len() > 1 { format!("合并 {} 项 · ", jobs.len()) } else { String::new() };
        let project = &self.data["project"];
        let args = json!({"ids":ids,"projectId":project["id"],"revision":project["revision"]});
        let mut actions = style::actions();
        let op = if step == "query" { "generate.status" } else { "generate.confirm" };
        for (operation, text) in [(op, title), ("generate.cancel", "取消本地草案")] {
            if matches!(step, "query" | "retrieve") && operation == "generate.cancel" { continue; }
            if step == "local" && operation != "generate.cancel" { continue; }
            let request = args.clone();
            actions = actions.child(self.action(format!("{step}-{operation}-{args}"), &format!("{prefix}{text}"),
                window, cx, move |this, cx| this.send(operation, request.clone(), cx)));
        }
        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cast_choices_keep_the_real_entity_and_variant_across_namesakes_and_renames() {
        let mut project = json!({"entities":[{"name":"夏","id":"a"},{"name":"夏","id":"b","variants":[{"name":"雨","id":"look"}]}]});
        let reference = json!({"entityId":"b","variantId":"look"});
        assert_eq!(looks(&project)[2].reference, reference);
        project["entities"][1]["name"] = json!("小夏");
        let choices = looks(&project);
        assert_eq!(choices[2].reference, reference);
        assert!(choices[2].title.contains("小夏·雨"));
        assert_ne!(choices[0].title, choices[1].title);
    }

    #[test]
    fn focused_jobs_only_select_their_own_output() {
        let project = json!({"assets":[{"id":"other"}, {"id":"result"}], "jobs":[
            {"id":"failed", "status":"failed", "input":{"kind":"image"}},
            {"id":"waiting", "status":"submitted", "input":{"kind":"image"}},
            {"id":"done", "status":"done", "input":{"kind":"image"}, "outputId":"result"}
        ]});
        assert_eq!(image_index(&project, &[0, 1], "failed"), None);
        assert_eq!(image_index(&project, &[0, 1], "waiting"), None);
        assert_eq!(image_index(&project, &[0, 1], "done"), Some(1));
        assert_eq!(image_index(&project, &[0], "done"), None);
    }

    #[test]
    fn historical_references_keep_original_metadata_after_relink() {
        let id = json!("portrait");
        let job = json!({"status":"done", "references":[{"id":"portrait", "path":"old.png", "updatedAt":1}]});
        let mut current = json!({"id":"portrait", "path":"new.png", "thumbnail":"new-thumb.png", "updatedAt":2});
        let original = original_reference(&job, 0, &id, Some(&current)).unwrap();
        assert_eq!(original["path"], "old.png");
        assert_eq!(reference_thumbnail(original, Some(&current), false), None);
        current["path"] = json!("old.png");
        assert_eq!(reference_thumbnail(&job["references"][0], Some(&current), false), None);
        assert_eq!(original_reference(&json!({"status":"done"}), 0, &id, Some(&current)), None);
        assert_eq!(original_reference(&json!({"status":"draft","remote":{"draftVersion":"1"}}), 0, &id, Some(&current)), None);
    }

    #[test]
    fn only_the_current_step_is_actionable_after_payment_or_submission() {
        let mut job = json!({"status":"draft", "input":{"kind":"video","provider":"dreamina"},
            "remote":{"projectId":"p","submitId":"s"}});
        assert_eq!(stage(&job), "upload");
        job["status"] = json!("quoted");
        assert_eq!(stage(&job), "pay");
        job["status"] = json!("submitted");
        assert_eq!(stage(&job), "query");
        job["remote"]["resourceId"] = json!("r");
        assert_eq!(stage(&job), "attach");
        job["input"]["kind"] = json!("image");
        assert_eq!(stage(&job), "retrieve");
        job["status"] = json!("unknown");
        assert_eq!(stage(&job), "query");
    }
}
