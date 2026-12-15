//! Keep the current work visible while editing or browsing the contact sheet.
use super::*;
use gpui::{ObjectFit, StyledImage, img};

const CODEX_MODELS: &[(&str, &str)] = &[
    ("gpt-image-2", "gpt-image-2"),
    ("gpt-image-2.5-flare", "2.5 Flare · 实验"),
    ("gpt-image-2.5-sunburst", "2.5 Sunburst · 实验"),
];

impl CreationPanel {
    pub(in crate::creation) fn images_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        for (key, value) in [("provider", "codex"), ("codexModel", "gpt-image-2"), ("quality", "auto")] {
            if self.form[key].is_null() { self.form[key] = json!(value); }
        }
        let prompt = label(&self.form["image"]["prompt"]).to_owned();
        let editor = style::settings_surface(p, cx).w(px(360.)).flex_grow(1.).p_4().gap_4()
            .child(style::actions().justify_between().child(studio::heading("图像创作"))
                .child(self.directory_kinds("provider", &[("codex", "Codex"), ("dreamina", "即梦")], window, cx)))
            .child(self.body_field("image.prompt", "画面描述", &prompt, window, cx))
            .child(self.image_references(window, cx))
            .child(self.image_parameters(window, cx))
            .child(div().flex().flex_col().gap_2()
                .child(style::actions().justify_between()
                    .child(self.action("image-reset", "重置草稿", window, cx, |this, _| this.reset_image_editor()))
                    .child(studio::primary(self.action("image-prepare", "新建草案", window, cx, |this, cx| {
                        this.prepare_draft(this.image_input(cx), cx);
                    }), p)))
                .child(studio::caption("草案保存在本机，上传和生成需在「生成任务」确认。", p)));
        div().w_full().min_w_0().max_w(px(1680.)).self_center().flex().flex_wrap().items_start().gap_4()
            .child(editor)
            .child(self.image_history(window, cx).w(px(408.)).flex_grow(6.))
    }

    fn image_parameters(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let mut params = div().min_w_0().flex().flex_col().gap_3();
        if self.form["provider"] == "codex" {
            let size = self.form["image"]["size"].as_str().unwrap_or("auto").to_owned();
            let model = label(&self.form["codexModel"]);
            let title = CODEX_MODELS.iter().find(|(id, _)| *id == model).map_or(model, |(_, name)| *name);
            let choices = CODEX_MODELS.iter().map(|&(id, name)| style::PickerChoice {
                value: id.to_owned(), label: name.to_owned(),
            }).collect();
            params = params
                .child(style::actions().justify_between().child("模型")
                    .child(self.studio_picker("image-model", title, choices, window, cx,
                        |this, id| this.form["codexModel"] = json!(id))))
                .child(style::actions().justify_between().child("质量")
                    .child(self.directory_kinds("quality", &[("auto", "自动"), ("low", "低"), ("medium", "中"), ("high", "高")], window, cx)))
                .child(self.field("image.size", "请求尺寸 · auto 或 宽x高", &size, window, cx))
                .child(studio::caption("最多 5 张 PNG / JPEG。模型、尺寸和质量为请求值，实际模型版本未知。", p));
        } else {
            let mut format = style::actions();
            for (key, title) in [("model", "即梦模型"), ("ratio", "画面比例"), ("resolution", "分辨率")] {
                let initial = label(&self.form["image"][key]).to_owned();
                let input = self.field(&format!("image.{key}"), title, &initial, window, cx);
                if key == "model" { params = params.child(input); }
                else { format = format.child(input.w(px(132.)).flex_grow(1.)); }
            }
            params = params.child(format);
        }
        params
    }

    pub(super) fn image_preview(&self, asset: &Value, role: &str, height: f32) -> Div {
        let p = self.palette;
        let mut well = studio::media_well().h(px(height));
        if let Some(path) = asset["thumbnail"].as_str().filter(|path| !path.is_empty()) {
            well = well.child(img(std::path::Path::new(path)).absolute().inset_0().size_full().object_fit(ObjectFit::Contain)
                .with_fallback(|| div().child("预览图读取失败").into_any_element()));
        } else { well = well.child(studio::caption("此图片暂无预览", p)); }
        let mut info = div().min_w_0().flex().items_center().gap_2()
            .child(studio::caption(role, p).flex_none().text_color(rgb(p.selection_ink())))
            .child(div().flex_1().min_w_0().truncate().child(label(&asset["name"]).to_owned()));
        if let (Some(w), Some(h)) = (asset["width"].as_u64(), asset["height"].as_u64()) {
            info = info.child(studio::caption(&format!("{w} × {h}"), p).flex_none());
        }
        div().min_w_0().w_full().flex().flex_col().gap_2().child(well).child(info)
    }

    fn image_history(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let project = &self.data["project"];
        let assets = rows(&project["assets"]);
        let mut history: Vec<_> = assets.iter().enumerate().filter_map(|(i, a)| (a["kind"] == "image").then_some(i)).collect();
        history.sort_by_key(|&i| std::cmp::Reverse(assets[i]["updatedAt"].as_u64()));
        let height = (window.viewport_size().height.as_f32() * 0.39).clamp(220., 490.);
        let mut stage = style::settings_surface(p, cx).p_4();
        let header = style::actions().justify_between().child(studio::heading("画面预览"));
        let Some(index) = image_index(project, &history, &self.selected) else {
            return stage.child(header.child(self.action("image-gallery-import", "打开素材库", window, cx,
                    |this, cx| this.show(CreationPage::Assets, cx))))
                .child(studio::media_well().h(px(height)).gap_4().bg(rgb(p.colors().background))
                    .child(studio::media_mark(false, p))
                    .child(studio::caption("导入的图片和生成结果会显示在这里", p)));
        };
        let selected = &assets[index];
        let pinned = history.iter().copied().find(|&i| assets[i]["id"] == self.form["compareImage"]);
        let pin = pinned.is_some();
        let output = selected["id"].clone();
        let compare = self.action("image-compare", if pin { "结束对比" } else { "固定为对照" }, window, cx,
            move |this, _| this.form["compareImage"] = if pin { Value::Null } else { output.clone() });
        stage = stage.child(header.child(studio::active(compare, pin, p)))
            .when(pinned == Some(index), |d| d.child(studio::caption("已固定对照图，请从下方选择另一张图片。", p)));
        let pair = std::iter::once((index, "当前")).chain(pinned.filter(|&i| i != index).map(|i| (i, "对照")));
        stage = stage.child(div().w_full().flex().flex_wrap().gap_3().children(pair.clone().map(|(i, role)|
            self.image_preview(&assets[i], &format!("{role}  #{}", i + 1), height).w(px(248.)).flex_grow(1.))));
        let output = selected["id"].clone();
        let is_reference = rows(&self.form["image"]["assetIds"]).contains(&output);
        let mut actions = style::actions().child(self.action("image-reference", if is_reference { "移出参考图" } else { "用作参考图" },
            window, cx, move |this, _| toggle(&mut this.form["image"]["assetIds"], &output)).selected(is_reference));
        for (key, title) in [("details", "图片信息"), ("use", "更多用途")] {
            let open = self.form["imagePane"] == key;
            actions = actions.child(studio::active(self.action(format!("image-{key}"), title, window, cx, move |this, _|
                this.form["imagePane"] = if open { Value::Null } else { json!(key) }), open, p));
        }
        stage = stage.child(actions);
        match label(&self.form["imagePane"]) {
            "details" => {
                let materials = assets.iter().map(|a| (label(&a["id"]), a)).collect();
                let entities = looks(project);
                let mut details = div().w_full().flex().flex_wrap().gap_3();
                for (i, role) in pair {
                    let asset = &assets[i];
                    let mut info = div().min_w_0().w(px(248.)).flex_grow(1.).flex().flex_col().gap_2()
                        .child(studio::caption(&format!("{role} · {}", label(&asset["path"])), p));
                    if let Some(record) = rows(&project["jobs"]).iter().find(|j| j["status"] == "done"
                        && j["input"]["kind"] == "image" && is_job_result(j, asset)) {
                        info = info.child(format!("发起人：{}", confirmation::origin(record)))
                            .child(studio::caption(&requested(record), p))
                            .child(label(&record["input"]["prompt"]).to_owned())
                            .child(self.job_references(record, &materials, &entities))
                            .child(self.reuse_image(record, "result", window, cx));
                    }
                    details = details.child(info);
                }
                stage = stage.child(details);
            }
            "use" => stage = stage.child(self.image_destinations(selected, window, cx)),
            _ => {}
        }
        let gallery = style::settings_surface(p, cx).p_4()
            .child(style::actions().justify_between().child(studio::heading("图片画廊"))
                .child(studio::caption(&format!("共 {} 张 · 最近更新在前", history.len()), p)))
            .child(div().id("image-history").w_full().max_h(px(310.)).overflow_y_scroll().flex().flex_col()
                .child(self.image_grid(history, Some(label(&selected["id"]).to_owned()), cx)));
        div().w_full().min_w_0().flex().flex_col().gap_3().child(stage).child(gallery)
    }

    fn image_destinations(&self, selected: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let project = &self.data["project"];
        let attach = self.form["attachImage"] == true;
        let mut body = div().flex().flex_col().gap_2().child(style::actions()
            .child(self.action("image-attach", "设为实体参考", window, cx,
                move |this, _| this.form["attachImage"] = json!(!attach)).selected(attach))
            .child(self.frame_destinations("image-result", &selected["id"], window, cx))
            .child(self.transfer_row(json!({"assetIds":[selected["id"]]}), window, cx)));
        if attach {
            let mut choices = style::actions();
            if rows(&project["entities"]).is_empty() {
                choices = choices.child(self.action("image-add-entity", "前往新建实体", window, cx,
                    |this, cx| this.show(CreationPage::Entities, cx)));
            }
            for look in looks(project) {
                choices = choices.child(self.look_action(look, LookTarget::Cover(selected["id"].clone()), false, window, cx));
            }
            body = body.child(choices);
        }
        body
    }
}
