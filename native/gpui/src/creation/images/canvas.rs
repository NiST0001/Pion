//! Keep the current work visible while editing or browsing the contact sheet.
use pion_native_dev::scroll::SmoothViewport;
use super::*;
use gpui::{ObjectFit, StyledImage, img, linear_color_stop, linear_gradient, retain_all};
use std::path::Path;

fn pane(p: NativePalette, cx: &App) -> Div {
    style::settings_surface(p, cx).p(px(14.)).gap_3()
}

fn scroll(id: &'static str, window: &mut Window, cx: &mut App) -> gpui::Stateful<Div> {
    div().id(id).w_full().min_h_0().flex_1().flex().flex_col().smooth_y(window, cx, None)
}

fn empty_canvas(p: NativePalette) -> Div {
    studio::media_well().min_h(px(300.)).flex_grow(1.).gap_5().px_4().text_center()
        .when(p == NativePalette::Contrast, |d| d.child(studio::media_mark(false, p)))
        .when(p != NativePalette::Contrast, |d| d.bg(linear_gradient(160.,
            linear_color_stop(rgb(0x191b20).opacity(0.88), 0.), linear_color_stop(rgb(0x241d1a).opacity(0.76), 1.)))
            .child(horizon()))
        .child(div().flex().flex_col().items_center().gap_2()
            .child(studio::heading("将图片拖到这里"))
            .child(studio::caption("在这里导入图片，或从素材库链接到「图像」", p)))
}

// One logical pixel grid for the whole vignette, including the sun's reflection.
fn horizon() -> impl IntoElement {
    gpui::canvas(|_, _, _| (), |area, _, window, _| {
        let unit = (area.size.width.as_f32() / 112.).min(4.);
        let rect = |x: i32, y: i32, w: i32, h: i32| gpui::bounds(
            area.center() + gpui::point(px(x as f32 * unit), px((y - 20) as f32 * unit)),
            gpui::size(px(w as f32 * unit), px(h as f32 * unit)));
        for (r, opacity) in [(16, 0.05), (12, 0.08), (10, 0.10)] {
            window.paint_quad(gpui::fill(rect(-r, 15 - r, r * 2, r * 2), rgb(0xff873c).opacity(opacity))
                .corner_radii(px(r as f32 * unit)));
        }
        let mut bar = |x, y, width, color| window.paint_quad(gpui::fill(rect(x, y, width, 1), rgb(color)));
        for (x, y) in [(-43, 13), (-32, 6), (-14, 9), (18, 4), (36, 10), (45, 16)] { bar(x, y, 1, 0xf5cb96); }
        for (y, half) in [3, 5, 6, 7, 8, 8, 9, 9, 9, 9, 9, 9, 8, 8, 7, 6, 5, 3].into_iter().enumerate() {
            bar(-half, 6 + y as i32, 2 * half, [0xffdf96, 0xffb458, 0xff8534, 0xf26128][y / 5]);
        }
        for (x, y, w) in [(-32, 13, 17), (-18, 14, 13), (9, 11, 8), (6, 17, 21), (-42, 19, 11)] {
            bar(x, y, w, 0xaf7658);
        }
        // The inward face of each stepped ridge catches the last warm light.
        for (x, top, light, shadow) in [(-11, 18, 0xdc8750, 0xab6049), (13, 16, 0xe59960, 0x9e5742),
            (-24, 10, 0xb46e51, 0x634744), (26, 13, 0xc37951, 0x554142),
            (-36, 17, 0x704b42, 0x37363d), (39, 19, 0x805342, 0x3e383d)] {
            let (left, right) = if x < 0 { (shadow, light) } else { (light, shadow) };
            for y in top..27 {
                let n = y - top;
                let span = 1 + n + n / 3;
                let edge = if x < 0 { n / 2 } else { -n / 2 };
                bar(x - span, y, span + edge, left);
                bar(x + edge, y, span - edge, right);
            }
        }
        for (x, y, w) in [(-50, 27, 100), (-38, 29, 19), (14, 29, 28), (-28, 31, 12), (10, 33, 11), (-16, 34, 6)] {
            bar(x, y, w, 0x775247);
        }
        for (x, y, w) in [(-13, 27, 26), (-9, 28, 15), (-6, 30, 15), (-7, 32, 8), (0, 34, 5), (-3, 37, 3)] {
            bar(x, y, w, if y < 31 { 0xffb458 } else { 0xe17b42 });
        }
    }).w_full().h(px(160.)).flex_none()
}

impl CreationPanel {
    pub(in crate::creation) fn images_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        for (key, value) in [("provider", "codex"), ("codexModel", "gpt-image-2"), ("quality", "auto")] {
            if self.form[key].is_null() { self.form[key] = json!(value); }
        }
        let prompt = label(&self.form["image"]["prompt"]).to_owned();
        let description = div().min_w_0().flex().flex_col().gap_3()
            .child(style::actions().justify_between().child(studio::heading("画面描述"))
                .child(studio::caption("输入 @ 选择素材、实体或变体", p)))
            .child(self.body_input("image.prompt", &prompt, window, cx).px_3().py_2().text_size(type_px(17.))
                .when(p != NativePalette::Contrast, |d| d.bg(rgb(0).opacity(0.18))))
            .child(self.image_references(window, cx));
        let generate = style::action("image-generate", "生成", self.ready(), self.wire.scope().epoch, p, window, cx)
            .on_click(cx.listener(|this, event, window, cx| {
                if !crate::controls::primary_activation(event) || !this.ready() || this.settings_composing(window, cx) { return; }
                this.send("generate.confirm", json!({"image":this.image_input(cx)}), cx);
                cx.stop_propagation();
            }));
        let header = style::actions().flex_none().justify_between()
            .child(self.image_title(layout::Pane::Editor, window, cx))
            .child(studio::primary(generate, p).w(px(96.)));
        let editor = pane(p, cx).child(header).child(scroll("image-editor", window, cx).child(
            div().min_w_0().flex_none().flex().flex_col().gap_4()
                .child(studio::caption("生成会发送描述和参考原图，可能消耗额度或产生费用。", p))
                .child(description).child(self.image_parameters(window, cx))));
        let (stage, gallery) = self.image_history(window, cx);
        self.image_panels(editor, stage, gallery, window, cx)
    }

    pub(in crate::creation) fn image_preview(&self, asset: &Value, path: Option<&Path>, role: &str, height: Option<f32>) -> Div {
        let p = self.palette;
        let mut well = studio::media_well().map(|d| match height {
            Some(height) => d.h(px(height)),
            None => d.min_h(px(140.)).flex_grow(1.),
        });
        if let Some(path) = path.filter(|path| !path.as_os_str().is_empty()) {
            // Keep decoded images only while their preview is mounted. Relinking changes the path.
            well = well.image_cache(retain_all(format!("image-preview-{}-{}", studio::id(asset), path.display())))
                .child(img(path).absolute().inset_0().size_full().object_fit(ObjectFit::Contain)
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

    fn image_history(&self, window: &mut Window, cx: &mut Context<Self>) -> (Div, Option<Div>) {
        let p = self.palette;
        let project = &self.data["project"];
        let assets = rows(&project["assets"]);
        let mut history: Vec<_> = self.page_assets().filter_map(|(i, a)| (a["kind"] == "image").then_some(i)).collect();
        history.sort_by_key(|&i| std::cmp::Reverse(assets[i]["updatedAt"].as_u64()));
        let stage = pane(p, cx);
        let header = style::actions().flex_none().justify_between().child(self.image_title(layout::Pane::Preview, window, cx));
        let Some(index) = image_index(project, &history, &self.selected) else {
            let well = if let Some(dots) = self.image_generation(cx) {
                studio::media_well().min_h(px(140.)).flex_grow(1.).child(dots)
            } else { empty_canvas(p) };
            return (stage.child(header.child(self.asset_import(window, cx)))
                .child(scroll("image-stage", window, cx).child(self.import_target(well, cx))), None);
        };
        let selected = &assets[index];
        let pinned = history.iter().copied().find(|&i| assets[i]["id"] == self.form["compareImage"]);
        let pin = pinned.is_some();
        let output = selected["id"].clone();
        let compare = self.action("image-compare", if pin { "结束对比" } else { "固定为对照" }, window, cx,
            move |this, _| this.form["compareImage"] = if pin { Value::Null } else { output.clone() });
        let stage = stage.child(header.child(studio::active(compare, pin, p, window, cx)));
        let mut content = div().w_full().min_w_0().flex().flex_col().gap_3().flex_shrink_0().flex_grow(1.)
            .when(pinned == Some(index), |d| d.child(studio::caption("已固定对照图，请从画廊选择另一张图片。", p)));
        let pair = std::iter::once((index, "当前")).chain(pinned.filter(|&i| i != index).map(|i| (i, "对照")));
        let views = pair.clone().map(|(i, role)| {
            let asset = &assets[i];
            let view = if i == index && let Some(dots) = self.image_generation(cx) {
                studio::media_well().min_h(px(140.)).child(dots)
            } else {
                self.image_preview(asset, self.original_path(asset).as_deref(), &format!("{role}  #{}", i + 1), None)
            }.w(px(248.)).flex_grow(1.);
            let view = if i == index { motion::page("image-current", i, view, p, window, cx) } else { view };
            self.asset_source(view.id(format!("preview-drag-{i}")), asset, cx)
        });
        content = content.child(div().w_full().flex().flex_wrap().flex_grow(1.).gap_3().children(views));
        let output = selected["id"].clone();
        let is_reference = rows(&self.form["image"]["assetIds"]).contains(&output);
        let reference = self.action("image-reference", if is_reference { "移出参考图" } else { "用作参考图" },
            window, cx, move |this, _| toggle(&mut this.form["image"]["assetIds"], &output));
        let mut actions = style::actions().child(studio::active(reference, is_reference, p, window, cx));
        for (key, title) in [("details", "图片信息"), ("use", "更多用途")] {
            let open = self.form["imagePane"] == key;
            actions = actions.child(studio::active(self.action(format!("image-{key}"), title, window, cx, move |this, _|
                this.form["imagePane"] = if open { Value::Null } else { json!(key) }), open, p, window, cx));
        }
        content = content.child(actions);
        let extra = match label(&self.form["imagePane"]) {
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
                            .child(self.reference_text(format!("record-prompt-{}", record["id"]), label(&record["input"]["prompt"]), cx))
                            .child(self.job_references(record, &materials, &entities, cx))
                            .child(self.reuse_image(record, "result", window, cx));
                    }
                    details = details.child(info);
                }
                Some((0, details))
            }
            "use" => Some((1, self.image_destinations(selected, window, cx))),
            _ => None,
        };
        content = content.children(motion::drawer("image-extra", extra, p, window, cx));
        let stage = stage.child(scroll("image-stage", window, cx).child(content));
        let gallery = pane(p, cx)
            .child(style::actions().flex_none().justify_between()
                .child(div().flex_1().min_w_0().flex().items_center().gap_3().child(self.image_title(layout::Pane::Gallery, window, cx))
                    .child(studio::caption(&format!("{} 张 · 最新在前", history.len()), p).truncate()))
                .child(self.asset_import(window, cx)))
            .child(scroll("image-history", window, cx).child(self.image_grid(history, Some(label(&selected["id"]).to_owned()), cx)));
        (stage, Some(gallery))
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
