//! Image editor and the module generation inbox. Video reviews reuse the receipt display.
use pion_native_dev::scroll::SmoothViewport;
use super::*;
use crate::controls::StatusHint;
use pion_native_dev::row_band::RowBand;

mod canvas;
mod confirmation;
mod layout;
mod parameters;
pub(super) use layout::Desk;
pub(super) use parameters::CODEX_MODELS;
mod redraft;

pub(super) fn toggle(list: &mut Value, item: &Value) {
    if let Some(items) = list.as_array_mut() {
        if items.contains(item) { items.retain(|v| v != item); }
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
    if job["outputIds"].is_array() { rows(&job["outputIds"]).contains(&asset["id"]) }
    else if job["outputId"].is_string() { asset["id"] == job["outputId"] }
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

// A prompt reference is a binding, not a manual selection in the picker.
fn reference_tile(image: &Value, prompt: &str, id: &Value, title: String) -> (String, bool) {
    if let Some(n) = rows(&image["assetIds"]).iter().position(|key| key == id) {
        (format!("{} · {title}", n + 1), image["pickImages"] == true)
    } else if mentions::referenced(prompt, id) {
        (format!("@ · {title}"), false)
    } else { (title, false) }
}

// A draft, local attachment or interrupted submit alone is no CLI receipt.
fn jimeng_submitted(job: &Value) -> bool {
    job["input"]["provider"] == providers::JIMENG
        && job["remote"]["threadId"].is_string() && job["remote"]["runId"].is_string()
}

fn prompt_title(job: &Value) -> &'static str {
    if jimeng_submitted(job) {
        if job["input"]["prompt"] == "" { "即梦 CLI · 未传 --prompt" } else { "实际提交的提示词 · --prompt" }
    } else if job["input"]["mode"] == "tts" { "台词" }
    else if job["status"] == "draft" { "待提交的提示词" }
    else { "任务提示词" }
}

fn original_reference<'a>(job: &'a Value, index: usize, id: &Value, current: Option<&'a Value>) -> Option<&'a Value> {
    if let Some(list) = job["references"].as_array() {
        return list.get(index).filter(|a| &a["id"] == id).or_else(|| list.iter().find(|a| &a["id"] == id));
    }
    if job["status"] == "draft" && job["remote"]["draftVersion"].is_null() { current } else { None }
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
        "t2i" => "文生图", "i2i" => "参考图编辑", "t2v" => "文生视频", "i2v" => "首帧 / 首尾帧", "m2v" => "多模态参考视频",
        "references" => "多帧参考", "animatic" => "分镜预演",
        "music" => "配乐", "tts" => "配音", "sfx" => "音效草案", other => other,
    }
}

pub(super) fn media_title(kind: &str) -> &str {
    match kind { "image" => "图像", "video" => "视频", "audio" => "音频", other => other }
}

pub(super) fn requested(job: &Value) -> String {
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
    let service = providers::title(label(&input["provider"]));
    let mut parts = vec![service.to_owned()];
    if !mode.is_empty() { parts.push(mode_title(mode).to_owned()); }
    if input["kind"] == "audio" {
        if let Some(n) = input["duration"].as_f64() { parts.push(format!("本地编排 {n} 秒")); }
        if let Some(voice) = input["voice"].as_str() { parts.push(format!("音色 {voice}")); }
    } else {
        if let Some(model) = job["remote"]["model"].as_str().or(input["model"].as_str()) {
            let name = match job["remote"]["requestedModel"].as_str() {
                Some(alias) if alias != model => format!("{alias} → {model}"),
                _ => model.to_owned(),
            };
            parts.push(format!("请求模型 {name}"));
        }
        for key in ["size", "quality", "ratio", "resolution", "effort"] {
            if let Some(value) = input[key].as_str() { parts.push(format!("{} {value}", providers::option_name(key))); }
        }
        if let Some(options) = input["options"].as_object() {
            for (key, value) in options {
                parts.push(format!("{} {}", providers::option_name(key), providers::option_caption(label(value))));
            }
        }
        if let Some(count) = job["remote"]["count"].as_str() { parts.push(format!("原件 {count} 份")); }
        if let Some(value) = input["seed"].as_i64() { parts.push(format!("种子 {value}")); }
        if let Some(value) = input["generateAudio"].as_bool() { parts.push(if value { "同步音频" } else { "静音" }.into()); }
        if !codex && let Some(n) = input["duration"].as_f64() { parts.push(format!("请求时长 {n} 秒")); }
        else if input["kind"] != "image" { parts.push("未指定请求时长".into()); }
    }
    parts.join(" · ")
}

impl CreationPanel {
    pub(super) fn jobs_visible(&self) -> bool {
        self.form["jobsOpen"] == true || self.page == CreationPage::Images
            && focused_job(&self.data["project"], &self.selected).is_some()
    }

    pub(super) fn show_jobs(&mut self, open: bool) {
        self.image_desk.cancel();
        self.picker.retire();
        if matches!(self.page, CreationPage::Video | CreationPage::Nodes) {
            if open { self.video.stop(); self.board.cancel(); }
        } else if let Some(job) = focused_job(&self.data["project"], &self.selected) {
            let result = self.page_assets().find(|(_, a)| a["kind"] == "image" && is_job_result(job, a))
                .map(|(_, a)| label(&a["id"]).to_owned());
            self.selected = result.unwrap_or_default();
        }
        if !open && self.page == CreationPage::Images { self.form["catalogRead"] = Value::Null; }
        self.form["nodeJob"] = Value::Null;
        self.form["deleteHistory"] = Value::Null;
        self.form["jobsOpen"] = json!(open);
        self.scroll.set_offset(Default::default());
    }

    // Keep the current inputs while visiting the project's references or entities.
    pub(super) fn park_image_editor(&mut self) {
        let mut values = json!({});
        for key in ["image", "provider", "quality", "codexModel", "compareImage"] {
            values[key] = self.form[key].take();
        }
        let mut fields = std::mem::take(&mut self.fields);
        fields.retain(|key, _| key.starts_with("image."));
        self.image_editor = Some(ImageEditor {
            values, fields, prompt: self.bodies.remove("image.prompt"), selected: std::mem::take(&mut self.selected),
        });
    }

    fn reset_image_editor(&mut self) {
        for key in ["image", "provider", "quality", "codexModel"] { self.form[key] = Value::Null; }
        self.fields.retain(|key, _| !key.starts_with("image."));
        self.bodies.remove("image.prompt");
    }

    fn image_references(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let image = &self.form["image"];
        let project = &self.data["project"];
        let prompt = self.value("image.prompt", cx);
        let mut references = Vec::new();
        for id in rows(&image["assetIds"]) {
            if !references.contains(id) { references.push(id.clone()); }
        }
        if prompt.contains("@【") {
            for a in rows(&project["assets"]) {
                if mentions::referenced(&prompt, &a["id"]) && !references.contains(&a["id"]) { references.push(a["id"].clone()); }
            }
        }
        let ids = references.as_slice();
        let entities = rows(&image["entities"]);
        let mut controls = style::actions();
        for (key, title, count) in [("pickImages", "参考图", ids.len()), ("pickLooks", "引用实体", entities.len())] {
            let open = image[key] == true;
            let mut text = format!("{} {title}", if open { "▾" } else { "＋" });
            if count > 0 { text.push_str(&format!(" · {count}")); }
            let toggle = self.action(format!("image-{key}"), &text, window, cx,
                move |this, _| this.form["image"][key] = json!(!open));
            controls = controls.child(studio::active(toggle, open, self.palette, window, cx));
        }
        let toolbar = style::actions().justify_between().child(controls)
            .when(self.form["provider"] == "codex", |d| d.child(studio::caption("PNG/JPEG 最多 5 张", self.palette)));
        let mut body = div().min_w_0().flex().flex_col().gap_2().child(toolbar);
        if image["pickImages"] == true || !ids.is_empty() {
            let items = rows(&project["assets"]).iter().enumerate().filter_map(|(i, a)|
                (a["kind"] == "image" && (ids.contains(&a["id"])
                    || image["pickImages"] == true && (assets::in_folder(a, assets::IMAGE_FOLDER) || assets::in_folder(a, "output:image")))).then_some(i)).collect();
            body = body.child(div().id("image-references").w_full().max_h(px(258.)).smooth_y(window, cx, None)
                .flex().flex_col().child(self.image_grid(items, None, cx)));
            for id in ids.iter().filter(|id| !rows(&project["assets"]).iter().any(|a| a["id"] == **id && a["kind"] == "image")) {
                let id = id.clone();
                body = body.child(self.action(format!("image-missing-{id}"), &format!("移除缺失的参考图 · {}", label(&id)),
                    window, cx, move |this, _| toggle(&mut this.form["image"]["assetIds"], &id)));
            }
            body = body.child(style::actions()
                .child(self.action("image-assets", "打开素材库", window, cx, |this, cx| this.show(CreationPage::Assets, cx)))
                .child(studio::caption(if prompt.contains("@【") { "删除描述里的 @ 素材标记可取消对应引用。" } else { "手选图片与实体图片一起提交。" }, self.palette)));
        }
        if image["pickLooks"] == true || !entities.is_empty() {
            body = body.child(div().id("image-looks").max_h(px(258.)).smooth_y(window, cx, None).flex().flex_col()
                .child(self.look_picker(None, false, image["pickLooks"] == true, "", window, cx).flex_none()))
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
                body = body.child(self.look_summary(look.entity, look.variant, &format!("{}. {}", i + 1, look.title), cx));
            } else {
                let item = item.clone();
                let key = owner.map(str::to_owned);
                buttons = buttons.child(self.action(format!("{owner:?}missing-{item}"), "移除失效引用", window, cx, move |this, cx| {
                    let draft = match &key { Some(key) => &mut this.form[key]["draft"], None => &mut this.form["image"] };
                    if single { draft["entity"] = Value::Null; } else { toggle(&mut draft["entities"], &item); }
                    if key.is_some() { this.property_changed(cx); }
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
        if !found && open { body = body.child(creation_hint("暂无匹配实体。", self.palette)); }
        body.child(buttons)
    }

    fn look_action(&self, look: Look<'_>, target: LookTarget, selected: bool,
        window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let reference = look.reference;
        let title = if selected { format!("✓ {}", look.title) } else { look.title };
        let mut hint = format!("{title}\n实体：{}", label(&reference["entityId"]));
        if let Some(id) = reference["variantId"].as_str() { hint.push_str(&format!("\n变体：{id}")); }
        let hint = gpui::SharedString::from(hint);
        let tip = links::look_link(&self.data["project"], look.entity, look.variant);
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
                this.property_changed(cx);
            }
        }).selected(selected).when(selected, |b| b.underline()).accessibility_label(hint.to_string())
            .tooltip(move |_, cx| cx.new(|_| tip.clone()).into()).into_any_element()
    }

    fn image_grid(&self, items: Vec<usize>, current: Option<String>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let owner = cx.weak_entity();
        let size = if current.is_some() { 124. } else { 108. };
        RowBand::squares(items.len(), size, 8., move |visible, grid, window, cx| {
            owner.update(cx, |view, cx| {
                let prompt = current.is_none().then(|| view.value("image.prompt", cx)).unwrap_or_default();
                visible.map(|i| {
                    let asset = &view.data["project"]["assets"][items[i]];
                    let mut title = format!("#{} · {}", items[i] + 1, label(&asset["name"]));
                    let (title, selected) = if let Some(current) = &current {
                        let pinned = asset["id"] == view.form["compareImage"];
                        if pinned { title = format!("对照 {title}"); }
                        (title, pinned || label(&asset["id"]) == current)
                    } else {
                        reference_tile(&view.form["image"], &prompt, &asset["id"], title)
                    };
                    view.image_tile(asset, current.as_deref(), &title, selected, grid.bounds(i).size.width.as_f32(), window, cx)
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
        let hint = gpui::SharedString::from(format!("{title} · {}", label(&asset["path"])));
        let picking = !history && self.form["image"]["pickImages"] == true;
        let referenced = !history && (selected || !picking || title.starts_with("@ · "));
        let thumb = self.thumb(label(&asset["thumbnail"]), (side - 16.).max(1.), (side - 42.).max(1.));
        let thumb = if referenced && picking {
            self.linked(thumb.id(format!("reference-image-{asset_id}")), links::asset_link(asset), cx).into_any_element()
        } else { thumb.into_any_element() };
        let tip = links::asset_link(asset);
        let button = style::selection_card(Button::new(id.clone()).disabled(!enabled)
            .when(enabled, |b| b.cursor_pointer()).focus_visible(|s| s.underline())
            .accessibility_label(hint.clone()).tooltip(move |_, cx| if history {
                cx.new(|_| StatusHint(hint.clone(), p == NativePalette::Contrast)).into()
            } else { cx.new(|_| tip.clone()).into() }), selected, p)
            .overflow_hidden().p(px(8.)).gap_1()
            .child(thumb)
            .child(div().w_full().text_left().truncate().text_size(type_px(15.)).line_height(px(20.))
                .text_color(rgb(p.colors().text)).child(title.to_owned()));
        let button = self.asset_source(button, asset, cx);
        self.asset_feedback(button, id, selected, window, cx)
            .on_click(cx.listener(move |this, event, window, cx| {
                if !this.ready() || !crate::controls::primary_activation(event) { return; }
                if history {
                    if let Some(swap) = &swap { this.form["compareImage"] = json!(swap); }
                    this.form["attachImage"] = Value::Null;
                    this.form["frameDestinations"] = Value::Null;
                    this.selected = asset_id.clone();
                } else if picking { toggle(&mut this.form["image"]["assetIds"], &json!(asset_id)); }
                else { this.view_original(&asset_id, window, cx); }
                cx.stop_propagation();
                cx.notify();
            })).with_images().into_any_element()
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
                this.show_jobs(false);
            }));
        }
        actions.child(self.action(format!("reuse-image-{source}-{id}"), "载入图像编辑器", window, cx, move |this, _| {
            let Some(job) = focused_job(&this.data["project"], &id) else { return; };
            let input = redraft::redraft_input(job);
            this.show_jobs(false);
            this.reset_image_editor();
            let service = label(&input["provider"]);
            this.form["provider"] = if service == "dreamina" { Value::Null } else { input["provider"].clone() };
            for key in ["prompt", "assetIds", "entities"] { this.form["image"][key] = input[key].clone(); }
            if service == "codex" {
                this.form["codexModel"] = input["model"].clone();
                this.form["quality"] = input["quality"].clone();
                this.form["image"]["size"] = input["size"].clone();
            } else if service != "dreamina" {
                for key in ["model", "ratio", "resolution", "effort", "size", "quality", "seed", "options"] {
                    this.form["image"][service][key] = input[key].clone();
                }
            }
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

pub(super) fn preview_cost(plan: &Value, service: &str) -> String {
    confirmation::cost(plan).unwrap_or_else(|| format!("确认后将向 {service} 提交，可能立即计费。"))
}

pub(super) fn job_page(job: &Value) -> CreationPage {
    if job["nodeId"].is_string() || job["canvasId"].is_string() { CreationPage::Nodes }
    else if job["input"]["sequenceId"].is_string() || job["input"]["kind"] != "image" { CreationPage::Video }
    else { CreationPage::Images }
}

fn job_clip_title(project: &Value, job: &Value) -> String {
    let input = &job["input"];
    let saved = label(&job["clipName"]).trim();
    let Some(sequence) = input["sequenceId"].as_str() else { return String::new() };
    let seq = studio::find(&project["sequences"], sequence);
    let video = seq.map_or("", |s| label(&s["name"]));
    let current = seq.and_then(|s| video::generation(s, label(&input["trackId"])))
        .map_or("", |(_, c)| label(&c["name"]).trim());
    let name = match (current, saved) {
        ("", old) => old.to_owned(),
        (now, old) if !old.is_empty() && now != old => format!("{now}（创建时：{old}）"),
        (now, _) => now.to_owned(),
    };
    if video.is_empty() || name.is_empty() { name } else { format!("{video} / {name}") }
}

fn history_matches(job: &Value, title: &str, query: &str) -> bool {
    let input = &job["input"];
    let remote = &job["remote"];
    let fields = [title, label(&input["prompt"]), label(&input["model"]), label(&remote["requestedModel"]),
        label(&input["provider"]), providers::title(label(&input["provider"])), label(&job["id"]),
        label(&remote["taskId"]), label(&remote["threadId"]), label(&remote["runId"])];
    query.split_whitespace().all(|word| fields.iter().any(|s| s.to_lowercase().contains(word)))
}

// A single confirmation batch always addresses one billing channel.
fn stage(job: &Value) -> &'static str {
    let provider = label(&job["input"]["provider"]);
    match label(&job["status"]) {
        "done" | "failed" => "history",
        _ if provider == "dreamina" => "legacy",
        "draft" | "preview" => match provider {
            "codex" => "submit", providers::JIMENG => providers::JIMENG, providers::EVO => providers::EVO,
            "local" => "local", _ => "history",
        },
        "submitted" if job["remote"]["ready"] == "true" => "retrieve",
        "submitted" | "unknown" => "query",
        _ => "history",
    }
}

impl CreationPanel {
    pub(super) fn module_jobs(&self) -> impl Iterator<Item = &Value> {
        rows(&self.data["project"]["jobs"]).iter().filter(|j| job_page(j) == self.page
            && (self.page != CreationPage::Nodes || j["nodeId"] == self.selected))
    }

    fn provider_controls(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let services = &self.data["providers"];
        let mut controls = style::actions().child(self.action("creation-check-services", "检查服务能力", window, cx,
            |this, cx| this.send("providers", json!({}), cx)));
        if !services.is_object() { return controls; }
        controls = controls.child(self.action("creation-hide-services", "收起结果", window, cx,
            |this, _| this.data["providers"] = Value::Null));
        let mut card = style::settings_surface(p, cx).child(controls)
            .child(creation_hint("仅检查本机版本和配置。账号权限与可用额度以服务方为准。", p));
        if self.page == CreationPage::Images {
            let codex = &services["codex"];
            let models = rows(&codex["models"]).iter().map(|m| {
                let mark = if m["experimental"] == true { "（实验）" } else if m["id"] == codex["defaultModel"] { "（默认）" } else { "" };
                format!("{}{mark}", label(&m["id"]))
            }).collect::<Vec<_>>().join("、");
            let quality = rows(&codex["qualities"]).iter().map(label).collect::<Vec<_>>().join(" / ");
            let size = &codex["size"];
            let refs = &codex["references"];
            card = card.child(style::settings_row("Codex Images", &models, p))
                .child(format!("描述上限 {} 字符 · 质量 {quality} · 尺寸 auto 或宽x高，边长为 {} 的倍数，最长 {} px，至多 {} 像素，长宽比上限 {}:1。",
                    codex["maxPromptLength"], size["step"], size["maxEdge"], size["maxPixels"], size["maxRatio"]))
                .child(format!("参考图至多 {} 张 PNG / JPEG，单张 {} MiB，合计 {} MiB、{} 像素。", refs["maxCount"],
                    refs["maxBytes"].as_u64().unwrap_or_default() >> 20, refs["totalBytes"].as_u64().unwrap_or_default() >> 20,
                    refs["totalPixels"]))
                .child(creation_hint(label(&codex["notice"]), p));
        }
        let cli = &services[providers::JIMENG];
        let status = if let Some(error) = cli["error"].as_str() { error.to_owned() }
            else { format!("jimeng-novel {}", label(&cli["version"])) };
        let key = if services[providers::EVO]["configured"] == true { "已配置 EVOLINK_API_KEY" }
            else { "请设置 EVOLINK_API_KEY 并重启 Oneiron" };
        card.child(style::settings_row("即梦 CLI（外部工具）", &status, p)).child(style::settings_row("EvoLink API", key, p))
    }

    fn attachment_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) -> BTreeMap<String, Div> {
        let ids: Vec<_> = self.module_jobs().filter(|job|
            matches!(stage(job), "local" | "retrieve") || (stage(job) == "query" && job["status"] == "unknown" && job["input"]["provider"] != "codex"))
            .map(|job| label(&job["id"]).to_owned()).collect();
        ids.into_iter().map(|id| {
            let key = format!("creation-original-{id}");
            let path = self.field(&key, "本机原件的完整路径", "", window, cx).flex_1().min_w(px(200.));
            let action = self.action(format!("creation-attach-{id}"), "关联本机原件", window, cx, {
                let id = id.clone();
                move |this, cx| {
                    let path = this.value(&key, cx);
                    this.send("generate.attach", json!({"id":id,"path":path}), cx);
                }
            });
            (id, style::actions().items_end().child(path).child(action))
        }).collect()
    }

    pub(super) fn preview_details(&self, plan: &Value, layer: Option<&studio::Surface>,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        let project = &self.data["project"];
        let input = &plan["input"];
        let prompt = plan["submissionPrompt"].as_str().unwrap_or_else(|| label(&input["prompt"]));
        let description = div().whitespace_normal().child(self.reference_text("review-prompt".into(), prompt, cx));
        let mut body = div().w_full().min_w_0().flex_none().flex().flex_col().gap_2()
            .child(self.section_on(layer, "review-text", "提交描述", true, description, window, cx))
            .child(self.section_on(layer, "review-params", "生成参数", false,
                div().whitespace_normal().child(requested(plan)), window, cx));
        if !rows(&input["assetIds"]).is_empty() || !rows(&input["entities"]).is_empty() {
            let assets = rows(&project["assets"]).iter().map(|a| (label(&a["id"]), a)).collect();
            body = body.child(self.section_on(layer, "review-files", "引用实体与原件", false,
                self.job_references(plan, &assets, &looks(project), cx), window, cx));
        }
        body
    }

    pub(super) fn upload_summary(plan: &Value) -> String {
        let input = &plan["input"];
        let files = rows(&input["assetIds"]).len();
        let mut text = if files == 0 { "无需上传原件".to_owned() }
            else { format!("上传 {files} 份原件（含元数据）") };
        if input["mode"] == "animatic" { text.push_str(" · 含无声分镜视频"); }
        let count = confirmation::image_count(input);
        if input["kind"] == "image" && count > 1 { text.push_str(&format!(" · 预计 {count} 张，可能按张计费")); }
        text
    }

    fn job_submission(&self, job: &Value, assets: &BTreeMap<&str, &Value>, entities: &[Look<'_>], cx: &Context<Self>) -> Div {
        let text = label(&job["input"]["prompt"]);
        div().min_w_0().flex().flex_col().gap_2().whitespace_normal()
            .child(studio::heading(prompt_title(job)))
            .when(!text.is_empty(), |d| d.child(div().min_w_0().pl_2()
                .child(self.reference_text(format!("job-prompt-{}", job["id"]), text, cx))))
            .child(self.job_references(job, assets, entities, cx))
    }

    fn job_references(&self, job: &Value, assets: &BTreeMap<&str, &Value>, entities: &[Look<'_>], cx: &Context<Self>) -> Div {
        let input = &job["input"];
        let mut body = div().min_w_0().flex().flex_col().gap_1();
        let cli = jimeng_submitted(job);
        let ids = rows(&input["assetIds"]);
        let submit = matches!(stage(job), "submit" | providers::JIMENG | providers::EVO);
        let title = if submit { "将上传的原件（含元数据）" } else { "参考原件" };
        let media = if input["mode"] == "animatic" { "首项为分镜视频 · 共 " } else { "" };
        if cli {
            body = body.child(studio::heading(&format!("实际提交的参考文件 · {media}{} 项", ids.len())));
        } else if !ids.is_empty() || submit {
            body = body.child(format!("{title} · {media}{} 项", ids.len()));
        }
        for (index, id) in ids.iter().enumerate() {
            let mut line = style::actions().child(format!("{}.", index + 1));
            if index == 0 && input["mode"] == "animatic" && job["status"] == "preview" {
                body = body.child(line.child("无声分镜视频 · 确认生成时在本机合成 MP4"));
                continue;
            }
            let current = assets.get(label(id)).copied();
            if let Some(asset) = original_reference(job, index, id, current) {
                if cli && let Some(kind @ ("image" | "video" | "audio")) = asset["kind"].as_str() {
                    line = line.child(studio::caption(&format!("--{kind}"), self.palette).text_color(rgb(self.palette.selection_ink())));
                }
                if let Some(path) = reference_thumbnail(asset, current, job["status"] == "draft") {
                    line = line.child(self.thumb(path, 72., 52.));
                }
                line = line.child(div().min_w_0().flex_1().child(confirmation::original_details(asset)));
                if let Some(a) = current.filter(|a| a["path"] == asset["path"]
                    && (!asset["updatedAt"].is_number() || a["updatedAt"] == asset["updatedAt"])) {
                    body = body.child(self.linked(self.asset_source(line.id(format!("job-ref-{}-{index}", label(&job["id"]))), a, cx), links::asset_link(a), cx));
                    continue;
                }
                match current {
                    Some(a) if a["path"] != asset["path"] => line = line.child("已重新关联 · 复用时使用当前素材"),
                    None => line = line.child("原素材已移除"),
                    _ => {}
                }
            } else { line = line.child(format!("缺少原件快照 · {}", label(id))); }
            body = body.child(line);
        }
        if !rows(&input["entities"]).is_empty() {
            body = body.child(studio::caption("工程实体 · 当前名称", self.palette));
        }
        for reference in rows(&input["entities"]) {
            if let Some(look) = entities.iter().find(|look| &look.reference == reference) {
                body = body.child(self.linked(div().id(format!("cast-{}-{reference}", label(&job["id"])))
                    .underline().child(look.title.clone()),
                    links::look_link(&self.data["project"], look.entity, look.variant), cx));
            } else { body = body.child(format!("实体已移除 · {reference}")); }
        }
        body
    }

    fn history_grid(&self, jobs: &[&Value], cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let owner = cx.weak_entity();
        let keys: Vec<_> = jobs.iter().map(|job| studio::id(job).to_owned()).collect();
        RowBand::squares(keys.len(), 224., 12., move |visible, grid, window, cx| {
            owner.update(cx, |view, cx| {
                let project = &view.data["project"];
                visible.map(|i| {
                    let Some(job) = studio::find(&project["jobs"], &keys[i]) else { return div().into_any_element() };
                    let side = grid.bounds(i).size.width.as_f32();
                    view.history_tile(job, side, window, cx)
                }).collect()
            }).unwrap_or_default()
        })
    }

    fn history_tile(&self, job: &Value, side: f32, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = self.palette;
        let project = &self.data["project"];
        let input = &job["input"];
        let kind = label(&input["kind"]);
        let clip = job_clip_title(project, job);
        let title = if clip.is_empty() { label(&input["prompt"]).trim().lines().next().unwrap_or(media_title(kind)) } else { &clip };
        let failed = job["status"] == "failed";
        let status = if failed { "失败" } else if job["remote"]["delivery"] == "manual" { "已关联" } else { "已完成" };
        let meta = format!("{} · {} · {status}", providers::title(label(&input["provider"])), media_title(kind));
        let output = job["outputId"].as_str().and_then(|id| studio::find(&project["assets"], id))
            .or_else(|| rows(&project["assets"]).iter().find(|a| is_job_result(job, a)));
        let height = (side - 76.).max(1.);
        let mut preview = studio::media_well().h(px(height));
        if let Some(path) = output.and_then(|a| a["thumbnail"].as_str()).filter(|s| !s.is_empty()) {
            preview = preview.child(self.thumb(path, (side - 16.).max(1.), height));
        } else if kind == "audio" {
            let samples = output.map_or(&[][..], |a| rows(&a["waveform"]));
            preview = if samples.is_empty() { preview.child("♪") }
                else { preview.child(assets::waveform(samples, p.selection_ink(), height * 0.65)) };
        } else {
            preview = preview.child(studio::media_mark(kind == "video", p));
        }
        let key = job["id"].clone();
        let id = ElementId::from(format!("history-tile-{key}"));
        let button = style::selection_card(Button::new(id.clone()).disabled(!self.ready()).cursor_pointer()
            .focus_visible(|s| s.underline()).accessibility_label(format!("{title} · {meta}")), false, p)
            .overflow_hidden().p(px(8.)).child(preview)
            .child(div().w_full().truncate().text_size(type_px(16.)).child(title.to_owned()))
            .child(studio::caption(&meta, p).w_full().truncate().when(failed, |d| d.text_color(rgb(p.colors().accent))));
        let button = button.when_some(output, |button, asset| self.asset_source(button, asset, cx));
        style::selection_feedback(button, id, self.wire.scope().epoch, self.ready(), 15., p, window, cx)
            .on_click(cx.listener(move |this, event, _, cx| {
                if !this.ready() || !crate::controls::primary_activation(event) { return; }
                this.show_jobs(true);
                this.form["nodeJob"] = key.clone();
                cx.stop_propagation();
                cx.notify();
            })).with_images().into_any_element()
    }

    pub(super) fn jobs_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut attachments = self.attachment_controls(window, cx);
        let search = self.search_input("job-history-search", "搜索片段、提示词、模型或任务编号", window, cx);
        let query = search.read(cx).value().trim().to_lowercase();
        let project = &self.data["project"];
        let selected = self.form["nodeJob"].as_str().unwrap_or(&self.selected);
        let focus = self.module_jobs().find(|j| j["id"] == selected);
        let jobs: Vec<_> = self.module_jobs().filter(|j| focus.is_none() || j["id"] == selected).collect();
        let p = self.palette;
        let back = match self.page {
            CreationPage::Video => "← 返回剪辑", CreationPage::Nodes => "← 返回节点", _ => "← 返回图像创作",
        };
        let mut inbox = div().w_full().min_w_0().max_w(px(1040.)).self_center().flex().flex_col().gap_4()
            .child(style::actions().justify_between().child(studio::heading(match self.page {
                CreationPage::Video => "视频任务", CreationPage::Nodes => "节点任务", _ => "图像任务",
            }))
                .child(self.action("creation-jobs-back", back, window, cx, |this, _| this.show_jobs(false))));
        if focus.is_some() {
            inbox = inbox.child(style::actions()
                .child(self.action("creation-jobs-all", "返回任务列表", window, cx, |this, _| {
                    this.show_jobs(true);
                })));
        }
        if jobs.is_empty() {
            return inbox.child(style::settings_surface(p, cx).items_center().py_6()
                .child(studio::caption("当前模块还没有生成任务。", p))).child(self.provider_controls(window, cx));
        }
        let assets: BTreeMap<_, _> = rows(&project["assets"]).iter().map(|a| (label(&a["id"]), a)).collect();
        let entities = looks(project);
        for (step, title, detail) in [
            ("query", "进行中与待核对", ""),
            (providers::JIMENG, "即梦 CLI · 待提交生成", "通过本机 CLI 发送描述和所列原件，可能立即消耗账号积分。请确认素材已获授权。无预报价。"),
            (providers::EVO, "EvoLink · 待提交生成", "将原件上传至 EvoLink 文件服务，按所选 API 模型付费生成。参考素材可能另计费，无预报价。"),
            ("submit", "Codex · 待提交生成", "一次确认后直接发送描述和所列原件。实际模型版本未报告，失败或中止也可能消耗额度。"),
            ("retrieve", "原件已就绪", "取回原图或视频并保存到本工程。已另选版本的片段保留当前选择。"),
            ("local", "本地声音草案", "可关联本机音频，加入素材库和片段版本。"),
            ("legacy", "旧版即梦画布记录", "原任务留档，已停用画布服务。"),
            ("history", "任务记录", ""),
        ] {
            let mut group: Vec<_> = jobs.iter().copied().filter(|j| stage(j) == step).collect();
            if group.is_empty() { continue; }
            let heading = format!("{title} · {}", group.len());
            let failed = group.iter().filter(|job| job["status"] == "failed").count();
            let title = if failed > 0 { format!("{heading} · {failed} 失败") } else { heading };
            let (section, open) = if focus.is_some() {
                (div().flex().flex_col().child(studio::heading(&title)), true)
            } else {
                self.section_header(None, step, &title, !matches!(step, "history" | "legacy"), window, cx)
            };
            if !open {
                inbox = inbox.child(section.children(motion::drawer(step, None, p, window, cx)));
                continue;
            }
            let mut card = style::settings_surface(p, cx).gap_3()
                .when(!detail.is_empty(), |d| d.child(studio::caption(detail, p)));
            let history = step == "history" && focus.is_none();
            let cards = self.form["historyList"] != true;
            if history {
                let total = group.len();
                let mut bar = style::actions().child(style::input(&search, p, cx).text_size(type_px(18.)).flex_1().min_w_0());
                if !query.is_empty() {
                    group.retain(|job| history_matches(job, &job_clip_title(project, job), &query));
                    let field = search.clone();
                    bar = bar.child(studio::caption(&format!("{} / {total}", group.len()), p))
                        .child(style::action("clear-history-search", "清空", self.enabled, self.wire.scope().epoch, p, window, cx).text_size(type_px(16.))
                            .on_click(cx.listener(move |_, _, window, cx| field.update(cx, |s, cx| s.set_value("", window, cx)))));
                }
                for (list, title) in [(false, "卡片"), (true, "列表")] {
                    let button = self.action(format!("history-layout-{list}"), title, window, cx, move |this, _| {
                        this.form["historyList"] = json!(list);
                        this.form["deleteHistory"] = Value::Null;
                    });
                    bar = bar.child(studio::active(button, cards != list, p, window, cx));
                }
                card = card.child(bar);
                if group.is_empty() { card = card.child(studio::caption("没有匹配的任务记录", p)); }
            }
            group.sort_by_key(|j| std::cmp::Reverse(j["createdAt"].as_u64()));
            if history && cards && !group.is_empty() {
                card = card.child(self.history_grid(&group, cx));
                inbox = inbox.child(section.children(motion::drawer(step, Some((1, card)), p, window, cx)));
                continue;
            }
            let batch = !matches!(step, "history" | "legacy") && group.len() > 1;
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
            for &job in &group {
                let id = job["id"].clone();
                let input = &job["input"];
                let kind = media_title(label(&input["kind"]));
                let state = match label(&job["status"]) {
                    "draft" => "草案", "quoted" => "已报价", "unknown" => "结果未知",
                    "submitted" if step == "retrieve" => "资源已就绪",
                    "submitted" if job["error"].is_string() => "待核对",
                    "submitted" => "生成中",
                    "done" if job["remote"]["delivery"] == "manual" => "已手动关联原件",
                    "done" => "已完成", "failed" => "失败", v => v,
                };
                let required = focus.is_some() || (matches!(step, "submit" | providers::JIMENG | providers::EVO)
                    && (!batch || picks.contains(&id)));
                let expanded = required || self.form["jobDetail"] == id;
                let mut header = style::actions().w_full().py_2();
                if let Some(path) = job["outputId"].as_str().and_then(|key| assets.get(key)).and_then(|a| a["thumbnail"].as_str()) {
                    header = header.child(self.thumb(path, 84., 64.));
                }
                let clip_title = job_clip_title(project, job);
                let prompt = label(&input["prompt"]).trim();
                let service = providers::title(label(&input["provider"]));
                let running = progress::running(job);
                let ink = p.colors();
                let color = if job["status"] == "done" && job["error"].is_null() { ink.muted } else { ink.accent };
                header = header.child(div().flex_1().min_w_0().flex().flex_col().gap_1()
                    .when(!clip_title.is_empty(), |d| d.child(studio::heading(&clip_title).truncate()))
                    .when(!expanded, |d| d.child(div().text_size(type_px(19.)).truncate()
                        .child(prompt.lines().next().unwrap_or(kind).to_owned())))
                    .child(style::actions()
                        .when(!running, |d| d.child(studio::caption(state, p).text_color(rgb(color))))
                        .child(studio::caption(&format!("{service} · {kind}"), p)))
                    .when(running, |d| d.child(studio::caption(&progress::job_status(job), p).text_color(rgb(color))))
                    .when(!expanded, |d| d.children(job["error"].as_str().map(|err| studio::caption(err, p).truncate()))));
                if !required {
                    let key = id.clone();
                    header = header.child(self.action(format!("job-detail-{id}"), if expanded { "收起" } else { "详情" },
                        window, cx, move |this, _| this.form["jobDetail"] = if expanded { Value::Null } else { key.clone() }));
                }
                if batch {
                    let selected = picks.contains(&id);
                    let key = id.clone();
                    header = header.child(self.action(format!("creation-batch-{step}-{id}"),
                        if selected { "✓ 已选" } else { "选择此项" }, window, cx,
                        move |this, _| toggle(&mut this.form["jobBatch"][step], &key)).selected(selected));
                }
                if matches!(job["status"].as_str(), Some("done" | "failed")) {
                    let args = json!({"id":id, "revision":project["revision"]});
                    let confirming = self.form["deleteHistory"] == args;
                    let title = if !confirming { "删除记录…" } else if job["nodeId"].is_string() && job["status"] == "done" {
                        "确认删除记录及全部输出文件"
                    } else { "确认删除记录" };
                    header = header.child(self.action(format!("job-delete-{id}"), title, window, cx, move |this, cx| {
                        if confirming {
                            this.form["deleteHistory"] = Value::Null;
                            this.send("history.delete", args.clone(), cx);
                        } else { this.form["deleteHistory"] = args.clone(); }
                    }));
                    if confirming {
                        header = header.child(self.action(format!("job-keep-{id}"), "取消", window, cx,
                            |this, _| this.form["deleteHistory"] = Value::Null));
                    }
                }
                if !expanded {
                    card = card.child(header);
                    continue;
                }
                let mut item = div().min_w_0().flex().flex_col().gap_2().child(header)
                    .child(self.job_submission(job, &assets, &entities, cx))
                    .child(studio::heading("生成参数与来源"))
                    .child(studio::caption(&format!("{} · {}", confirmation::origin(job), requested(job)), p));
                if let Some(sheet) = input["cueSheet"].as_str() {
                    item = item.child(creation_hint(&format!("本地时间表（仅供编排）\n{sheet}"), p));
                }
                let seq = input["sequenceId"].as_str().and_then(|key| rows(&project["sequences"]).iter().find(|s| s["id"] == key));
                let key = label(&input["trackId"]);
                let target = seq.and_then(|s| video::generation(s, key));
                let track = target.map(|(_, block)| block);
                if let Some(sequence) = input["sequenceId"].as_str().filter(|_| clip_title.is_empty()) {
                    let name = seq.and_then(|s| s["name"].as_str()).unwrap_or(sequence);
                    let lane = track.and_then(|t| t["name"].as_str()).unwrap_or_else(|| label(&input["trackId"]));
                    item = item.child(format!("{name} / {lane}"));
                }
                if input["sequenceId"].is_string() && input["kind"] == "video" {
                    item = item.child(creation_hint("每个片段提交一项；切镜与关键帧时刻仅作文字引导。", p));
                }
                if step == "submit" {
                    let folder = job["nodeId"].as_str().map(|id| format!("output:node:{id}"))
                        .unwrap_or_else(|| "output:image".into());
                    let dir = self.data["assetDirectories"][&folder].as_str().unwrap_or("assets");
                    item = item.child(format!("保存到：{} › {} › {}.png",
                        assets::project_directory(&self.data), dir.replace('/', " › "), label(&id)));
                }
                if let Some(cost) = confirmation::cost(job) { item = item.child(cost); }
                let remote = &job["remote"];
                if let Some(task) = remote["taskId"].as_str() {
                    item = item.child(format!("任务：{task}"));
                } else if let (Some(thread), Some(run)) = (remote["threadId"].as_str(), remote["runId"].as_str()) {
                    item = item.child(format!("任务：{thread} / {run}"));
                }
                if let Some(error) = job["error"].as_str() {
                    item = item.child(error.replace("请取消原卡片，重新创建生成草案", "请在编辑器中重新选择模型和参数。"));
                }
                let output = if let Some(id) = job["outputId"].as_str() { assets.get(id).copied() }
                    else if job["status"] == "done" { assets.values().copied().find(|a| is_job_result(job, a)) }
                    else { None };
                if let Some(asset) = output {
                    if focus.is_some() && asset["kind"] == "image" {
                        let thumbnail = asset["thumbnail"].as_str().map(std::path::Path::new);
                        let preview = self.image_preview(asset, thumbnail, "任务结果", Some(268.)).id(format!("result-preview-{id}"));
                        item = item.child(self.asset_source(preview, asset, cx));
                    }
                    let result = div().id(format!("job-result-{id}")).child(format!("本地结果：{}", confirmation::original_details(asset)));
                    item = item.child(self.asset_source(result, asset, cx));
                    if let Some(note) = redraft::duration_difference(input, asset) {
                        item = item.child(note);
                    }
                    if asset["kind"] == "audio" || asset["kind"] == "video" && track.is_some() {
                        item = item.child(self.generation_review(job, asset, track, window, cx));
                    }
                } else if focus.is_some() && input["kind"] == "image" {
                    item = item.child("此任务暂无本地图像结果。");
                }
                if let Some(controls) = attachments.remove(label(&id)) {
                    item = item.child(controls);
                }
                if let Some(key) = job["nodeId"].as_str().filter(|id| studio::find(&project["nodes"], id).is_some()) {
                    let key = key.to_owned();
                    item = item.child(style::actions().child(self.action(format!("creation-view-node-{id}"), "定位到节点", window, cx,
                        move |this, cx| this.locate_node(&key, cx))));
                } else if input["kind"] != "image" && input["provider"] != "dreamina"
                    && matches!(job["status"].as_str(), Some("draft" | "done" | "failed")) {
                    item = item.child(self.redraft_row(job, track, target.is_some_and(|(t,_)| t["locked"] == true), window, cx));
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
            if !chosen.is_empty() && !matches!(step, "history" | "legacy") {
                if batch { card = card.child(confirmation::summary(step, chosen)); }
                card = card.child(self.job_actions(step, chosen, window, cx));
            }
            inbox = inbox.child(section.children(motion::drawer(step, Some((0, card)), p, window, cx)));
        }
        inbox.child(self.provider_controls(window, cx))
    }

    fn job_actions(&self, step: &str, jobs: &[&Value], window: &mut Window, cx: &mut Context<Self>) -> Div {
        let title = match step {
            "submit" => "确认提交生成", providers::JIMENG => "确认提交并消耗积分",
            providers::EVO => "确认上传并付费生成", "retrieve" => "确认取回原件", _ => "核对原任务",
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
    fn prompt_tiles_keep_their_marker_without_latching_selection_lights() {
        let id = json!("a");
        let tile = |image: Value| reference_tile(&image, "@【海#a】", &id, "海".into());
        assert_eq!(tile(json!({})), ("@ · 海".into(), false));
        assert!(!tile(json!({"pickImages":true})).1);
        assert_eq!(tile(json!({"assetIds":["a"]})), ("1 · 海".into(), false));
        assert!(tile(json!({"assetIds":["a"],"pickImages":true})).1);
    }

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
    fn reference_toggle_never_adds_library_links_or_leaves_duplicates() {
        let mut data = json!({"assetIds":["a","a"], "links":["image"]});
        for _ in 0..3 {
            toggle(&mut data["assetIds"], &json!("a"));
            assert_eq!(data["assetIds"], json!([]));
            toggle(&mut data["assetIds"], &json!("a"));
            assert_eq!(data["assetIds"], json!(["a"]));
        }
        assert_eq!(data["links"], json!(["image"]));
    }

    #[test]
    fn jobs_follow_the_initiating_module() {
        let mut j = json!({"input":{"kind":"image"}});
        assert_eq!(job_page(&j), CreationPage::Images);
        let mut panel = CreationPanel::new(Default::default());
        panel.page = CreationPage::Nodes;
        panel.data = json!({"project":{"jobs":[{"nodeId":"a"},{"nodeId":"b"}]}});
        panel.selected = "a".into();
        assert_eq!(panel.module_jobs().collect::<Vec<_>>(), vec![&json!({"nodeId":"a"})]);
        j["nodeId"] = json!("deleted");
        assert_eq!(job_page(&j), CreationPage::Nodes);
        j["input"]["kind"] = json!("video");
        assert_eq!(job_page(&j), CreationPage::Nodes);
        assert_eq!(job_page(&json!({"input":{"kind":"audio"}})), CreationPage::Video);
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

        let mut panel = CreationPanel::new(Default::default());
        panel.page = CreationPage::Images;
        panel.data["project"] = project;
        panel.data["project"]["assets"][1]["kind"] = json!("image");
        panel.data["project"]["assets"][1]["links"] = json!(["image"]);
        panel.selected = "done".into();
        assert!(panel.jobs_visible());
        panel.show_jobs(true);
        assert!(panel.jobs_visible());
        assert_eq!(panel.selected, "result");
        panel.show_jobs(false);
        assert!(!panel.jobs_visible());
        assert_eq!(panel.selected, "result");
        panel.data["project"]["assets"][1]["links"] = json!(["canvas:default"]);
        panel.selected = "done".into();
        panel.show_jobs(false);
        assert!(panel.selected.is_empty() && panel.page_assets().next().is_none());
    }

    #[test]
    fn preview_uses_the_project_original_even_with_a_cached_thumbnail() {
        let mut panel = CreationPanel::new(Default::default());
        panel.data = json!({"entry":{"file":"/工程/海/project.oneironproj"}});
        let mut asset = json!({"id":"a","path":"assets/日落.png","thumbnail":"/工程/海/Cache/a.jpg"});
        assert_eq!(panel.original_path(&asset).unwrap(), std::path::Path::new("/工程/海/assets/日落.png"));
        asset["path"] = json!("assets/重连.png");
        assert_eq!(panel.original_path(&asset).unwrap(), std::path::Path::new("/工程/海/assets/重连.png"));
        asset["path"] = Value::Null;
        assert!(panel.original_path(&asset).is_none());
    }

    #[test]
    fn history_search_matches_renames_and_keeps_the_saved_name_after_removal() {
        let job = json!({"id":"abc","clipName":"雨夜","input":{"sequenceId":"s","trackId":"c","prompt":"车站","model":"Seedance"},
            "remote":{"runId":"RUN-123"}});
        let project = json!({"sequences":[{"id":"s","name":"序章","tracks":[{"id":"lane","generations":[{"id":"c","name":"夜行"}]}]}]});
        let title = job_clip_title(&project, &job);
        assert!(history_matches(&job, &title, "序章 夜行 雨夜 车站 seed run-123"));
        assert!(!history_matches(&job, &title, "海边"));
        assert_eq!(job_clip_title(&Value::Null, &job), "雨夜");
    }

    #[test]
    fn cli_details_require_submission_ids_and_keep_drafts_separate() {
        let mut job = json!({"status":"draft","input":{"provider":"jimeng-novel","prompt":"镜头 1\n雨夜"}});
        assert_eq!(prompt_title(&job), "待提交的提示词");
        job["status"] = json!("done");
        assert!(!jimeng_submitted(&job));
        job["remote"] = json!({"threadId":"th","runId":"r"});
        assert_eq!(prompt_title(&job), "实际提交的提示词 · --prompt");
        job["input"]["prompt"] = json!("");
        assert_eq!(prompt_title(&job), "即梦 CLI · 未传 --prompt");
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
    fn only_the_current_service_and_step_can_be_confirmed() {
        let mut job = json!({"status":"draft", "input":{"kind":"video","provider":"dreamina"}});
        assert_eq!(stage(&job), "legacy");
        for provider in [providers::JIMENG, providers::EVO] {
            job["input"]["provider"] = json!(provider);
            job["status"] = json!("draft");
            job["remote"] = Value::Null;
            assert_eq!(stage(&job), provider);
            job["status"] = json!("submitted");
            assert_eq!(stage(&job), "query");
            job["remote"]["ready"] = json!("true");
            assert_eq!(stage(&job), "retrieve");
            job["status"] = json!("unknown");
            assert_eq!(stage(&job), "query");
        }
    }
}
