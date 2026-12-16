use super::*;
use crate::controls::{RowBand, StatusHint, primary_activation};
use gpui::{ExternalPaths, canvas, fill, point, size};
use gpui_base::input::InputEvent;
use std::{collections::BTreeSet, path::PathBuf};

mod references;
mod proxies;
mod transfer;
mod menu;
pub(super) use menu::Menu;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Edit { Name, Folder, Tags, Relink }

impl Edit {
    const ALL: [Self; 4] = [Self::Name, Self::Folder, Self::Tags, Self::Relink];

    fn labels(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Name => ("name", "名称", "重命名"),
            Self::Folder => ("folder", "目录 · 留空移回根目录", "移动"),
            Self::Tags => ("tags", "标签 · 用逗号分隔，留空清除", "替换标签"),
            Self::Relink => ("asset-relink", "新文件的完整路径", "重新链接"),
        }
    }

    fn batch(self) -> bool { matches!(self, Self::Folder | Self::Tags) }

    fn initial(self, asset: &Value) -> String {
        match self {
            Self::Tags => tags(asset).collect::<Vec<_>>().join("，"),
            Self::Relink => String::new(),
            _ => label(&asset[self.labels().0]).to_owned(),
        }
    }

    fn request(self, ids: &[String], value: &str) -> (&'static str, Value) {
        if self == Self::Relink { return ("assets.relink", json!({"id":ids[0], "path":value})); }
        let value = if self == Self::Tags {
            json!(value.split([',', '，', '、']).map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>())
        } else { json!(value.trim()) };
        ("assets.update", json!({"ids":ids, (self.labels().0):value}))
    }
}

fn tags(asset: &Value) -> impl Iterator<Item = &str> {
    rows(&asset["tags"]).iter().map(label)
}

fn matches_asset(asset: &Value, form: &Value, query: &str) -> bool {
    let kind = label(&form["assetKind"]);
    (kind.is_empty() || asset["kind"] == kind)
        && form["assetFolder"].as_str().is_none_or(|folder| asset["folder"] == folder)
        && form["assetTag"].as_str().is_none_or(|tag| tags(asset).any(|t| t == tag))
        && (query.is_empty() || ["name", "folder", "path"].map(|key| label(&asset[key])).into_iter()
            .chain(tags(asset)).any(|s| s.to_lowercase().contains(query)))
}

fn media_info(asset: &Value) -> String {
    let mut info = match label(&asset["kind"]) { "image" => "图像", "audio" => "音频", _ => "视频" }.to_owned();
    if let (Some(w), Some(h)) = (asset["width"].as_u64(), asset["height"].as_u64()) {
        info.push_str(&format!(" · {w}×{h}"));
    }
    if let Some(d) = asset["duration"].as_f64() { info.push_str(&format!(" · {d:.2} 秒")); }
    if let Some(fps) = asset["fps"].as_f64() { info.push_str(&format!(" · {fps:.2} fps")); }
    info
}

// Keep columns anchored to the whole glass face, sampling only its visible slice.
pub(super) fn waveform_canvas(color: u32, height: f32, max_columns: Option<usize>,
    sample: impl Fn(usize, usize) -> Option<f64> + 'static) -> impl IntoElement {
    canvas(|_, _, _| (), move |bounds, _, window, _| {
        let columns = (bounds.size.width.as_f32() / 3.) as usize;
        let count = columns.min(max_columns.unwrap_or(columns)).max(1);
        let bounds = style::projected_icon(bounds);
        let shown = bounds.intersect(&window.content_mask().bounds);
        if shown.is_empty() { return; }
        let left = bounds.left().as_f32() as f64;
        let pitch = bounds.size.width.as_f32() as f64 / count as f64;
        let first = ((shown.left().as_f32() as f64 - left) / pitch).floor() as usize;
        let end = ((shown.right().as_f32() as f64 - left) / pitch).ceil() as usize;
        for i in first..end.min(count) {
            let Some(peak) = sample(i, count) else { continue };
            let height = (bounds.size.height * peak as f32).max(px(1.));
            let origin = point(px((left + i as f64 * pitch) as f32), bounds.center().y - height * 0.5);
            window.paint_quad(fill(gpui::Bounds::new(origin, size(px(pitch as f32 * 0.68), height)), rgb(color)));
        }
    }).w_full().h(px(height))
}

pub(super) fn waveform(samples: &[Value], color: u32, height: f32) -> impl IntoElement + use<> {
    let levels: Vec<_> = samples.iter().map(Value::as_f64).collect();
    waveform_canvas(color, height, Some(levels.len()), move |i, count| {
        levels[i * levels.len() / count..(i + 1) * levels.len() / count].iter().flatten().copied().reduce(f64::max)
    })
}

impl CreationPanel {
    pub(super) fn search_input(&mut self, key: &str, placeholder: &'static str, window: &mut Window,
        cx: &mut Context<Self>) -> Entity<InputState> {
        self.fields.entry(key.to_owned()).or_insert_with(|| {
            let field = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
            cx.subscribe(&field, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) { cx.notify(); }
            }).detach();
            field
        }).clone()
    }

    pub(super) fn directory_search(&mut self, key: &str, title: &str, window: &mut Window,
        cx: &mut Context<Self>) -> (Div, String) {
        let search = self.search_input(key, "", window, cx);
        (self.field(key, title, "", window, cx), search.read(cx).value().trim().to_lowercase())
    }

    pub(super) fn directory_kinds(&self, key: &'static str, choices: &[(&'static str, &str)],
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        style::actions().children(choices.iter().map(|&(kind, name)| {
            let selected = label(&self.form[key]) == kind;
            let action = self.action(format!("{key}-{kind}"), name, window, cx, move |this, _| this.form[key] = json!(kind))
                .when(self.page == CreationPage::Images, |b| b.px(px(6.)).w(px(if key == "provider" { 80. } else { 52. })).flex_grow(1.));
            studio::active(action, selected, self.palette, window, cx).when(selected, |b| b.underline())
        }))
    }

    pub(super) fn asset_import(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        self.import_target(style::actions().child(self.path_button(Choose::Import, window, cx)), cx)
    }

    pub(super) fn import_target(&self, area: Div, cx: &mut Context<Self>) -> Div {
        area.on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
            this.import = Some(AssetImport::Selected(paths.paths().to_vec()));
            cx.notify();
        }))
    }

    fn asset_card(&self, asset: &Value, slot: gpui::Bounds<gpui::Pixels>, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let side = slot.size.width.as_f32();
        let id = label(&asset["id"]).to_owned();
        let key = ElementId::from(format!("asset-{id}"));
        let selected = self.form["assetIds"][&id] == true;
        let p = self.palette;
        let ink = if selected { p.selection_ink() } else { p.colors().text };
        let forced = p == NativePalette::Contrast;
        let name = label(&asset["name"]);
        let info = media_info(asset);
        let location = std::iter::once(label(&asset["folder"])).chain(tags(asset))
            .filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
        let hint = gpui::SharedString::from(format!("{name} · {info}\n{}\n{location}", label(&asset["path"])));
        let peaks = rows(&asset["waveform"]);
        let cover = label(&asset["thumbnail"]);
        let mut preview = div().w_full().min_h_0().flex_1().flex().flex_col().items_center().justify_center().gap_1();
        let has_cover = !cover.is_empty() || asset["kind"] == "video";
        if has_cover {
            let height = (side - if peaks.is_empty() { 98. } else { 124. }).max(0.);
            preview = preview.child(self.hover_thumb(asset, slot, (side - 28.).max(0.), height, window, cx));
        }
        if !peaks.is_empty() {
            preview = preview.child(waveform(peaks, ink, if has_cover { 22. } else { 64. }));
        }
        let focus = window.use_keyed_state((key.clone(), "focus"), cx, |_, cx| cx.focus_handle()).read(cx).clone();
        let button = style::selection_card(Button::new(key.clone()).track_focus(&focus).disabled(!self.ready())
            .when(self.ready(), |b| b.cursor_pointer()).focus_visible(|s| s.underline())
            .accessibility_label(hint.clone()).tooltip(move |_, cx| cx.new(|_| StatusHint(hint.clone(), forced)).into()), selected, p)
            .overflow_hidden().text_left().child(preview)
            .child(div().w_full().truncate().text_color(rgb(ink)).text_size(px(18.)).line_height(px(25.))
                .child(format!("{}{name}", if selected { "✓ " } else { "" })))
            .children([info, location].into_iter().map(|text| div().w_full().truncate().text_size(px(14.))
                .line_height(px(20.)).text_color(rgb(p.colors().muted)).child(text)));
        let target = id.clone();
        let trigger = focus.clone();
        let keyboard = id.clone();
        style::selection_feedback(button, key, self.wire.scope().epoch, self.ready(), 15., p, window, cx)
            .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                this.open_asset_menu(&target, &trigger, event.position, false, window, cx);
            }))
            .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "f2" && !event.is_held && event.keystroke.modifiers == Default::default() {
                    this.open_asset_menu(&keyboard, &focus, slot.center(), true, window, cx);
                }
            }))
            .on_click(cx.listener(move |this, event, _, cx| {
                if !this.ready() || !primary_activation(event) { return; }
                this.form["assetIds"][&id] = json!(!selected);
                this.reset_asset_editor();
                cx.notify();
            })).with_images().into_any_element()
    }

    fn selected_assets(&self) -> Vec<String> {
        rows(&self.data["project"]["assets"]).iter().map(|a| label(&a["id"]))
            .filter(|&id| self.form["assetIds"][id] == true).map(str::to_owned).collect()
    }

    // A secondary click inside a batch keeps the batch. Outside it, target just that card.
    fn target_asset(&mut self, id: &str) {
        if self.form["assetIds"][id] == true { return; }
        self.form["assetIds"] = json!({(id):true});
        self.reset_asset_editor();
    }

    fn reset_asset_editor(&mut self) {
        self.close_transfer();
        self.close_asset_menu();
        self.form["assetPanel"] = Value::Null;
        self.form["assetReference"] = Value::Null;
        for edit in Edit::ALL { self.fields.remove(edit.labels().0); }
    }

    fn asset_editor(&mut self, ids: &[String], window: &mut Window, cx: &mut Context<Self>) -> Div {
        let single = if let [id] = ids { studio::find(&self.data["project"]["assets"], id) } else { None };
        let values = Edit::ALL.map(|edit| (edit, single.map(|asset| edit.initial(asset)).unwrap_or_default()));
        let mut editor = style::settings_card(&format!("整理所选 · {} 项", ids.len()), "", self.palette, cx);
        for (edit, initial) in values {
            if !edit.batch() && ids.len() != 1 { continue; }
            let (key, title, action) = edit.labels();
            let ids = ids.to_vec();
            let mut line = style::actions().items_end().child(self.field(key, title, &initial, window, cx).flex_1());
            if edit == Edit::Relink { line = line.child(self.path_button(Choose::File(key), window, cx)); }
            editor = editor.child(line.child(self.action(format!("update-asset-{key}"), action, window, cx, move |this, cx| {
                let (op, args) = edit.request(&ids, &this.value(key, cx));
                this.send(op, args, cx);
            })));
        }
        editor
    }

    pub(super) fn assets_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if !self.selected.is_empty() {
            let id = std::mem::take(&mut self.selected);
            self.target_asset(&id);
        }
        let import = self.asset_import(window, cx).w_full()
            .child(studio::caption("可多选，或将图片、视频、音频拖到这里", self.palette));
        let mut page = div().w_full().min_w_0().flex().flex_col().gap_3().child(import);
        let (search, query) = self.directory_search("asset-search", "搜索名称、路径、目录和标签", window, cx);
        let assets = rows(&self.data["project"]["assets"]);
        if assets.is_empty() { return page; }
        let mut filters = self.directory_kinds("assetKind", &[("", "全部"), ("image", "图像"), ("video", "视频"), ("audio", "音频")], window, cx);
        let mut tools = style::settings_surface(self.palette, cx).child(search);
        for (key, title) in [("assetFolder", "目录"), ("assetTag", "标签")] {
            let open = self.form["assetBrowse"] == key;
            let display = |s: &str| if s.is_empty() { "根目录".to_owned() } else { s.to_owned() };
            let selected = self.form[key].as_str();
            let text = selected.map_or_else(|| title.to_owned(), |s| format!("{title} · {}", display(s)));
            let active = open || selected.is_some();
            let toggle = self.action(key, &text, window, cx, move |this, _| {
                this.form["assetBrowse"] = if open { Value::Null } else { json!(key) };
            });
            filters = filters.child(studio::active(toggle, active, self.palette, window, cx).when(active, |b| b.underline()));
        }
        tools = tools.child(filters);
        let facets = self.form["assetBrowse"].as_str().map(|key| {
            let (key, values): (_, BTreeSet<_>) = if key == "assetFolder" {
                ("assetFolder", assets.iter().map(|a| label(&a["folder"])).collect())
            } else { ("assetTag", assets.iter().flat_map(tags).collect()) };
            let mut choices = style::actions().child(self.action("all-asset-values", "全部", window, cx, move |this, _| {
                this.form[key] = Value::Null; this.form["assetBrowse"] = Value::Null;
            }));
            for value in values {
                let choice = value.to_owned();
                choices = choices.child(self.action(format!("{key}:{value}"), if value.is_empty() { "根目录" } else { value }, window, cx, move |this, _| {
                    this.form[key] = json!(choice); this.form["assetBrowse"] = Value::Null;
                }).selected(self.form[key] == value));
            }
            ((key == "assetTag") as usize, choices)
        });
        tools = tools.children(motion::drawer("asset-filters", facets, self.palette, window, cx));
        let selected = self.selected_assets();
        let visible: Vec<_> = assets.iter().enumerate().filter_map(|(i, a)| matches_asset(a, &self.form, &query).then_some(i)).collect();
        let mut actions = style::actions().child(format!("{} 项 · 已选 {}", visible.len(), selected.len()))
            .child(self.action("select-matching-assets", "全选结果", window, cx, move |this, _| {
                this.form["assetIds"] = Value::Null;
                for asset in rows(&this.data["project"]["assets"]) {
                    if matches_asset(asset, &this.form, &query) { this.form["assetIds"][label(&asset["id"])] = json!(true); }
                }
                this.reset_asset_editor();
            }));
        let ids = selected.clone();
        actions = actions.child(self.action("rebuild-previews", if ids.is_empty() { "补齐预览" } else { "补齐所选预览" },
            window, cx, move |this, cx| this.send("previews.rebuild", if ids.is_empty() { json!({}) } else { json!({"ids":ids}) }, cx)));
        if !selected.is_empty() {
            actions = actions.child(self.action("clear-assets", "清空选择", window, cx, |this, _| {
                this.form["assetIds"] = Value::Null;
                this.reset_asset_editor();
            }));
            for (key, title) in [("edit", "整理"), ("references", "查看引用")] {
                let active = self.form["assetPanel"] == key;
                if key == "references" && selected.len() != 1 && !active { continue; }
                actions = actions.child(self.action(format!("{key}-assets"), title, window, cx, move |this, _| {
                    this.reset_asset_editor();
                    if !active { this.form["assetPanel"] = json!(key); }
                }).selected(active).when(active, |b| b.underline()));
            }
            actions = actions.child(self.transfer_row(json!({"assetIds": selected}), window, cx));
        }
        page = page.child(tools.child(actions)).child(self.proxy_controls(&selected, window, cx));
        let detail = if self.form["assetPanel"] == "edit" && !selected.is_empty() {
            Some((0, self.asset_editor(&selected, window, cx)))
        } else if self.form["assetPanel"] == "references"
            && let Some(id) = self.form["assetReference"].as_str().or_else(|| selected.first().map(String::as_str)) {
            Some((1, self.asset_references(id, window, cx)))
        } else { None };
        page = page.children(motion::drawer("asset-details", detail, self.palette, window, cx));
        let owner = cx.weak_entity();
        page = page.children(self.asset_popup(selected.len(), window, cx));
        page.child(RowBand::squares(visible.len(), 204., 12., move |range, grid, window, cx| {
            owner.update(cx, |view, cx| {
                range.map(|i| view.asset_card(&view.data["project"]["assets"][visible[i]],
                    grid.bounds(i), window, cx)).collect()
            }).unwrap_or_default()
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_target_keeps_a_batch_or_replaces_it_and_retires_the_editor() {
        let mut panel = CreationPanel::new(Rc::new(Cell::new(0)));
        panel.data = json!({"project":{"assets":[{"id":"a"},{"id":"b"},{"id":"c"}]}});
        panel.form = json!({"assetIds":{"b":true,"a":true},"assetPanel":"edit"});
        panel.target_asset("b");
        assert_eq!(panel.selected_assets(), ["a", "b"]);
        panel.target_asset("c");
        assert_eq!(panel.selected_assets(), ["c"]);
        assert!(panel.form["assetPanel"].is_null());
    }

    #[test]
    fn asset_search_combines_kind_exact_folder_tag_and_case_insensitive_query() {
        let asset = json!({"kind":"video", "folder":"", "name":"Day 01.mov", "tags":["海边", "Wide Shot"]});
        let mut form = json!({"assetFolder":"", "assetTag":"海边", "assetKind":"video"});
        assert!(matches_asset(&asset, &form, "day"));
        assert!(matches_asset(&asset, &form, "wide shot"));
        form["assetFolder"] = json!("海边");
        assert!(!matches_asset(&asset, &form, ""));
        form["assetFolder"] = Value::Null;
        form["assetKind"] = json!("audio");
        assert!(!matches_asset(&asset, &form, ""));
    }
}
