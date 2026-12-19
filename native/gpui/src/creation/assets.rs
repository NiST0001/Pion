use pion_native_dev::scroll::SmoothViewport;
use super::*;
use crate::controls::{RowBand, RowGrid, StatusHint, primary_activation};
use gpui::{ExternalPaths, Pixels, ScrollDelta, ScrollEvent, canvas, fill, point, size};
use gpui_base::input::InputEvent;
use std::{collections::BTreeSet, path::PathBuf};

mod drag;
mod viewer;
pub(crate) use drag::dragging_asset;
mod references;
mod proxies;
mod transfer;
mod menu;
pub(super) use menu::Menu;

const GAP: f32 = 12.;
const MIN_ZOOM: i32 = -2;
const MAX_ZOOM: i32 = 4;

#[derive(Default)]
pub(super) struct Grid {
    clipboard: Option<menu::clipboard::Selection>,
    zoom: i32,
    pixels: f32,
    measured: Option<(RowGrid, usize, Pixels)>,
}

impl Grid {
    // Each step clears the grid's 25% automatic enlargement between column changes.
    fn side(zoom: i32) -> f32 { 204. * 1.3_f32.powi(zoom) }

    fn steps(&mut self, delta: ScrollDelta) -> i32 {
        match delta {
            ScrollDelta::Lines(lines) => {
                self.pixels = 0.;
                if lines.y == 0. { 0 } else { lines.y.signum() as i32 }
            }
            ScrollDelta::Pixels(delta) => {
                self.pixels += delta.y.as_f32();
                let steps = (self.pixels / 32.).trunc() as i32;
                self.pixels %= 32.;
                steps
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Edit { Name, NewTag, RenameTag, Relink, NewFolder }

impl Edit {
    const FIELDS: [Self; 2] = [Self::Name, Self::Relink];

    fn labels(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Name => ("name", "文件名", "重命名"),
            Self::NewFolder => ("new-folder", "文件夹名称", "创建"),
            Self::NewTag => ("new-tag", "标签名称", "新建并添加"),
            Self::RenameTag => ("rename-tag", "标签名称", "修改标签"),
            Self::Relink => ("asset-relink", "新文件的完整路径", "重新链接"),
        }
    }


    fn initial(self, asset: &Value) -> String {
        match self {
            Self::NewTag | Self::RenameTag => String::new(),
            Self::Relink => String::new(),
            Self::Name => file_name(asset).to_owned(),
            _ => label(&asset[self.labels().0]).to_owned(),
        }
    }

    fn request(self, ids: &[String], value: &str) -> (&'static str, Value) {
        if self == Self::NewFolder { return ("assets.createFolder", json!({"name":value.trim()})); }
        if self == Self::Relink { return ("assets.relink", json!({"id":ids[0], "path":value})); }
        let value = value.trim();
        ("assets.update", json!({"ids":ids, (self.labels().0):value}))
    }
}

pub(super) fn file_name(asset: &Value) -> &str {
    std::path::Path::new(label(&asset["path"])).file_name()
        .and_then(|name| name.to_str()).unwrap_or_else(|| label(&asset["name"]))
}

fn tags(asset: &Value) -> impl Iterator<Item = &str> {
    rows(&asset["tags"]).iter().map(label)
}

pub(super) const IMAGE_FOLDER: &str = "image";

fn primary_folder(asset: &Value) -> String {
    asset["folderId"].as_str().map(str::to_owned).unwrap_or_else(|| format!("folder:{}", label(&asset["folder"])))
}

#[derive(Default)]
struct FolderCounts {
    total: usize,
    images: usize,
    entries: BTreeMap<String, (usize, usize)>,
}

fn folder_counts<'a>(assets: impl Iterator<Item = &'a Value>) -> FolderCounts {
    let mut counts = FolderCounts::default();
    for asset in assets {
        counts.total += 1;
        counts.images += usize::from(asset["kind"] == "image");
        let home = primary_folder(asset);
        counts.entries.entry(home.clone()).or_default().0 += 1;
        for link in rows(&asset["links"]).iter().map(label).collect::<BTreeSet<_>>() {
            if link != home { counts.entries.entry(link.to_owned()).or_default().1 += 1; }
        }
    }
    counts
}

pub(super) fn project_directory(data: &Value) -> &str {
    std::path::Path::new(label(&data["entry"]["file"])).parent()
        .and_then(|dir| dir.file_name()).and_then(|name| name.to_str())
        .or_else(|| data["project"]["name"].as_str()).unwrap_or("素材库")
}

fn original_crumbs(data: &Value, asset: &Value) -> String {
    let mut parts = label(&asset["path"]).split('/');
    parts.next_back();
    std::iter::once(project_directory(data)).chain(parts).collect::<Vec<_>>().join(" › ")
}

fn folder_title(folder: &Value) -> String {
    match label(&folder["name"]) { "" => "assets".to_owned(), name => name.to_owned() }
}

pub(super) fn folder_titles(data: &Value) -> impl Iterator<Item = (&str, String)> {
    let folders = rows(&data["assetFolders"]);
    let mut names = BTreeMap::<_, (usize, usize)>::new();
    for f in folders { names.entry(label(&f["name"])).or_default().0 += 1; }
    folders.iter().map(move |f| {
        let mut title = folder_title(f);
        let (total, number) = names.get_mut(label(&f["name"])).unwrap();
        if *total > 1 {
            *number += 1;
            title.push_str(&format!(" · #{number}"));
        }
        (studio::id(f), title)
    })
}

pub(super) fn in_folder(asset: &Value, id: &str) -> bool {
    asset["folderId"].as_str().map_or_else(|| id.strip_prefix("folder:") == Some(label(&asset["folder"])), |key| key == id)
        || rows(&asset["links"]).iter().any(|link| link == id)
}

fn folder_branch<'a>(data: &'a Value, id: &'a str) -> BTreeSet<&'a str> {
    let mut branch = BTreeSet::from([id]);
    for item in rows(&data["assetTree"]) {
        if item["shortcut"] != true && branch.contains(label(&item["parent"])) { branch.insert(studio::id(item)); }
    }
    branch
}

fn matching_assets(data: &Value, form: &Value, query: &str) -> Vec<usize> {
    let kind = label(&form["assetKind"]);
    let mut linked = BTreeSet::new();
    if !query.is_empty() {
        linked.extend(folder_titles(data).filter_map(|(id, name)| name.to_lowercase().contains(query).then_some(id)));
    }
    rows(&data["project"]["assets"]).iter().enumerate().filter(|(_, asset)| {
        (kind.is_empty() || asset["kind"] == kind)
            && form["assetFolder"].as_str().is_none_or(|folder| in_folder(asset, folder))
            && form["assetTag"].as_str().is_none_or(|tag| tags(asset).any(|t| t == tag))
            && (query.is_empty() || ["name", "folder", "path"].map(|key| label(&asset[key])).into_iter()
                .chain(tags(asset)).any(|s| s.to_lowercase().contains(query))
                || rows(&asset["links"]).iter().any(|link| linked.contains(label(link))))
    }).map(|(i, _)| i).collect()
}

pub(super) fn media_info(asset: &Value) -> String {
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
    pub(super) fn original_path(&self, asset: &Value) -> Option<PathBuf> {
        let project = std::path::Path::new(self.data["entry"]["file"].as_str()?);
        Some(project.parent()?.join(asset["path"].as_str()?))
    }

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

    pub(super) fn asset_folder(&self) -> Option<String> {
        match self.page {
            CreationPage::Images => Some(IMAGE_FOLDER.into()),
            CreationPage::Video => Some(self.video.asset_folder()),
            CreationPage::Nodes => Some(format!("canvas:{}", self.board.canvas)),
            CreationPage::Assets => self.form["assetFolder"].as_str().map(str::to_owned),
            _ => None,
        }
    }

    // Pickers retain access to their own outputs; library navigation stays exact.
    pub(super) fn page_assets(&self) -> impl DoubleEndedIterator<Item = (usize, &Value)> {
        let folder = self.asset_folder();
        let outputs = self.module_outputs(folder.as_deref().unwrap_or_default());
        rows(&self.data["project"]["assets"]).iter().enumerate()
            .filter(move |(_, a)| folder.as_deref().is_none_or(|key| in_folder(a, key))
                || a["folderId"].as_str().is_some_and(|k| outputs.contains(k))
                || rows(&a["links"]).iter().any(|l| outputs.contains(label(l))))
    }

    pub(super) fn module_outputs(&self, key: &str) -> BTreeSet<&str> {
        if self.page == CreationPage::Assets { return BTreeSet::new(); }
        if key == IMAGE_FOLDER { return BTreeSet::from(["output:image"]); }
        let parent = format!("outputs:{key}");
        rows(&self.data["assetTree"]).iter().filter(|f| f["parent"] == parent).map(studio::id).collect()
    }

    pub(super) fn asset_import(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        self.import_target(style::actions().child(self.path_button(Choose::Import, window, cx)), cx)
    }

    pub(super) fn import_target(&self, area: Div, cx: &mut Context<Self>) -> Div {
        area.on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
            this.import = Some(AssetImport::Selected(paths.paths().to_vec(), this.asset_folder()));
            cx.notify();
        }))
    }

    pub(super) fn asset_feedback(&self, card: Button, key: ElementId, selected: bool,
        window: &mut Window, cx: &mut Context<Self>) -> style::Projected<Button> {
        style::selection_feedback(card, key.clone(), self.wire.scope().epoch, self.ready(), 15., self.palette, window, cx)
            .relative().child(crate::controls::selection_corners(key, selected, self.palette))
    }

    fn asset_card(&self, asset: &Value, slot: gpui::Bounds<gpui::Pixels>, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let side = slot.size.width.as_f32();
        let id = label(&asset["id"]).to_owned();
        let key = ElementId::from(format!("asset-{id}"));
        let selected = self.form["assetIds"][&id] == true;
        let p = self.palette;
        let ink = p.colors().text;
        let forced = p == NativePalette::Contrast;
        let name = file_name(asset);
        let info = media_info(asset);
        let links = rows(&asset["links"]);
        let linked = self.form["assetFolder"].is_string() && links.contains(&self.form["assetFolder"]);
        let mut location = Vec::new();
        let folder = label(&asset["folder"]);
        if !folder.is_empty() { location.push(folder.to_owned()); }
        for link in links {
            if let Some(f) = studio::find(&self.data["assetFolders"], label(link)) {
                location.push(format!("↗ {}", folder_title(f)));
            }
        }
        location.extend(tags(asset).map(str::to_owned));
        let location = location.join(" · ");
        let original = original_crumbs(&self.data, asset);
        let current = label(&self.form["assetFolder"]);
        let expected = self.data["assetDirectories"][current].as_str().unwrap_or("assets");
        let show_original = linked || label(&asset["path"]).rsplit_once('/').is_some_and(|(dir, _)| dir != expected);
        let hint = gpui::SharedString::from(format!("{name} · {info}\n原件：{original} › {name}\n{location}"));
        let lines = if show_original { [original, info] } else { [info, location] };
        let peaks = rows(&asset["waveform"]);
        let cover = label(&asset["thumbnail"]);
        let mut preview = div().w_full().min_h_0().flex_1().flex().flex_col().items_center().justify_center().gap_1();
        let has_cover = !cover.is_empty() || asset["kind"] == "video";
        let details = if side < 150. { usize::from(show_original) } else if side < 192. { 1 } else { 2 };
        if has_cover {
            let waveform = if peaks.is_empty() { 0. } else { 26. };
            let height = (side - 58. - details as f32 * 20. - waveform).max(0.);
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
            .child(div().w_full().flex().items_center().gap_1()
                .children(tags(asset).take(if side < 150. { 1 } else { 3 }).map(|tag| self.tag_dot(tag)))
                .child(div().min_w_0().truncate().text_color(rgb(ink)).text_size(type_px(18.)).line_height(px(25.))
                    .when(linked, |d| d.child("↗ 链接 · ")).child(name.to_owned())))
            .children(lines.into_iter().take(details).map(|text| div().w_full().truncate().text_size(type_px(14.))
                .line_height(px(20.)).text_color(rgb(p.colors().muted)).child(text)));
        let target = id.clone();
        let trigger = focus.clone();
        let keyboard = id.clone();
        let button = self.asset_source(button, asset, cx);
        let folder = self.asset_folder().unwrap_or_else(|| primary_folder(asset));
        let button = self.asset_destination(button, folder, cx);
        let card = self.asset_feedback(button, key, selected, window, cx)
            .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                this.open_asset_menu(Some(&target), &trigger, event.position, false, window, cx);
            }))
            .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                if event.is_held || event.keystroke.modifiers != Default::default() { return; }
                if event.keystroke.key == "f11" {
                    this.view_original(&keyboard, window, cx);
                    cx.stop_propagation();
                } else if event.keystroke.key == "f2" {
                    this.open_asset_menu(Some(&keyboard), &focus, slot.center(), true, window, cx);
                }
            }))
            .on_click(cx.listener(move |this, event, window, cx| {
                if !this.ready() || !primary_activation(event) { return; }
                if event.click_count() == 2 { return this.view_original(&id, window, cx); }
                this.form["pickedFolder"] = Value::Null;
                this.form["assetIds"][&id] = json!(!selected);
                this.reset_asset_editor();
                cx.notify();
            })).with_images();
        if asset["kind"] != "audio" { return card.into_any_element(); }
        div().relative().size_full().child(card)
            .child(div().absolute().top_2().right_2().occlude()
                .child(self.audition_button(asset, "library", window, cx))).into_any_element()
    }

    fn select_matching(&mut self, query: &str) {
        self.form["pickedFolder"] = Value::Null;
        self.form["assetIds"] = Value::Null;
        for index in matching_assets(&self.data, &self.form, query) {
            self.form["assetIds"][studio::id(&self.data["project"]["assets"][index])] = json!(true);
        }
        self.reset_asset_editor();
    }

    fn selected_assets(&self) -> Vec<String> {
        rows(&self.data["project"]["assets"]).iter().map(|a| label(&a["id"]))
            .filter(|&id| self.form["assetIds"][id] == true).map(str::to_owned).collect()
    }

    // A secondary click inside a batch keeps the batch. Outside it, target just that card.
    fn target_asset(&mut self, id: &str) {
        self.form["pickedFolder"] = Value::Null;
        if self.form["assetIds"][id] == true { return; }
        self.form["assetIds"] = json!({(id):true});
        self.reset_asset_editor();
    }

    pub(super) fn reset_asset_editor(&mut self) {
        self.close_transfer();
        self.close_asset_menu();
        self.form["assetPanel"] = Value::Null;
        self.form["assetReference"] = Value::Null;
        for edit in Edit::FIELDS { self.fields.remove(edit.labels().0); }
    }

    fn asset_editor(&mut self, ids: &[String], window: &mut Window, cx: &mut Context<Self>) -> Div {
        let single = if let [id] = ids { studio::find(&self.data["project"]["assets"], id) } else { None };
        let values = Edit::FIELDS.map(|edit| (edit, single.map(|asset| edit.initial(asset)).unwrap_or_default()));
        let mut editor = style::settings_card(&format!("整理所选 · {} 项", ids.len()), "", self.palette, cx);
        for (edit, initial) in values {
            if ids.len() != 1 { continue; }
            let (key, title, action) = edit.labels();
            let ids = ids.to_vec();
            let mut line = style::actions().items_end().child(self.field(key, title, &initial, window, cx).flex_1());
            if edit == Edit::Relink { line = line.child(self.path_button(Choose::File(key), window, cx)); }
            editor = editor.child(line.child(self.action(format!("update-asset-{key}"), action, window, cx, move |this, cx| {
                let (op, args) = edit.request(&ids, &this.value(key, cx));
                this.send(op, args, cx);
            })));
        }
        editor.child(style::action("asset-move", "移动到目录…", self.ready(), self.wire.scope().epoch, self.palette, window, cx)
            .on_click(cx.listener(|this, event, window, cx| {
                if primary_activation(event) { this.open_move(window, cx); }
            }))).child(self.tag_editor(window, cx))
    }

    fn asset_wheel(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.modifiers != gpui::Modifiers::control() {
            self.asset_grid.pixels = 0.;
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
        if !self.enabled || self.asset_menu.is_some() { return; }
        let state = &mut self.asset_grid;
        let Some((grid, count, offset)) = state.measured else { return };
        let Some(index) = grid.nearest(event.position, count) else { return };
        let steps = state.steps(event.delta);
        if steps == 0 { return; }
        let layout = |level| grid.resized_squares(Grid::side(level), GAP);
        // Collapse levels that all fill a narrow pane, including after a resize.
        let mut limit = MAX_ZOOM;
        while limit > MIN_ZOOM && layout(limit - 1).bounds(0).size == layout(limit).bounds(0).size {
            limit -= 1;
        }
        let zoom = (state.zoom.min(limit) + steps).clamp(MIN_ZOOM, limit);
        if zoom == state.zoom { return; }
        state.zoom = zoom;
        let next = layout(zoom);
        // Work from the last painted grid even if several wheel events arrive before redraw.
        // GPUI clamps to the new scroll range during the next layout.
        if event.position.y >= grid.bounds(0).top() {
            let from = grid.bounds(index);
            let to = next.bounds(index);
            let fraction = ((event.position.y - from.top()) / from.size.height).clamp(0., 1.);
            let dy = from.top() - to.top() + (from.size.height - to.size.height) * fraction;
            self.scroll.set_offset(point(px(0.), (offset + dy).min(px(0.))));
        }
        cx.notify();
    }

    fn visit_asset_folder(&mut self, id: &str) {
        self.audition.stop();
        let group = studio::find(&self.data["assetTree"], id).is_some_and(|f| f["group"] == true);
        self.form["assetGroup"] = if group { json!(id) } else { Value::Null };
        self.form["assetFolder"] = if group || id.is_empty() { Value::Null } else { json!(id) };
        for field in ["pickedFolder", "assetBrowse", "assetTag", "assetKind", "assetIds"] { self.form[field] = Value::Null; }
        self.fields.remove("asset-search");
        self.reset_asset_editor();
        self.scroll.set_offset(Default::default());
    }

    fn library_folders(&self, page_focus: &gpui::FocusHandle, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let current = label(&self.form["assetFolder"]);
        let group = label(&self.form["assetGroup"]);
        let p = self.palette;
        let tree = &self.data["assetTree"];
        let mut trail = Vec::new();
        let mut key = if group.is_empty() { current } else { group };
        while !key.is_empty() && key != "folder:" {
            let Some(item) = studio::find(tree, key) else { break };
            trail.push((key, label(&item["name"])));
            key = label(&item["parent"]);
        }
        trail.extend([("folder:", "assets"), ("", project_directory(&self.data))]);
        trail.reverse();
        let destination = |id: &str| {
            if id.is_empty() || id == "folder:" { return Some("folder:".to_owned()); }
            let item = studio::find(tree, id)?;
            if item["group"] == true { item["destination"].as_str().map(str::to_owned) } else { Some(id.to_owned()) }
        };
        let mut crumbs = div().id("asset-path").w_full().min_w_0().flex().items_center().gap_1();
        for (index, (id, title)) in trail.iter().enumerate() {
            let target = id.to_string();
            let active = *id == if group.is_empty() { current } else { group };
            let button = self.action(format!("asset-crumb:{index}:{id}"), title, window, cx, move |this, _| {
                if !active { this.visit_asset_folder(&target); }
            }).flex_none().max_w(px(260.)).truncate();
            let button = button.when_some(destination(id), |b, folder| self.asset_destination(b, folder, cx));
            if index > 0 { crumbs = crumbs.child("›"); }
            crumbs = crumbs.child(studio::active(button, active, p, window, cx));
        }
        let path = div().flex().flex_col().gap_2().w_full().child(crumbs.smooth_x(window, cx, None));
        let parent = if current.is_empty() { group } else if current == "folder:" { "" } else { current };
        if !rows(tree).iter().any(|f| f["parent"] == parent) { return path; }
        let counts = folder_counts(rows(&self.data["project"]["assets"]).iter());
        let mut cards = style::actions().w_full();
        let mut children = BTreeMap::new();
        for item in rows(tree) {
            *children.entry(label(&item["parent"])).or_insert(0usize) += 1;
        }
        for folder in rows(tree).iter().filter(|f| f["parent"] == parent) {
            let id = studio::id(folder);
            let name = label(&folder["name"]).to_owned();
            let shortcut = folder["shortcut"] == true;
            let detail = if shortcut {
                format!("↗ {}", label(&self.data["assetDirectories"][id]))
            } else if folder["group"] == true {
                format!("{} 个目录", children.get(id).copied().unwrap_or_default())
            } else {
                let (own, links) = counts.entries.get(id).copied().unwrap_or_default();
                format!("{} 项 · {links} 个链接", own + links)
            };
            let key = ElementId::from(format!("assetFolder:{id}"));
            let target = id.to_owned();
            let hint = gpui::SharedString::from(format!("{name} · {detail}"));
            let forced = p == NativePalette::Contrast;
            let focus = window.use_keyed_state((key.clone(), "focus"), cx, |_, cx| cx.focus_handle()).read(cx).clone();
            let button = style::selection_card(Button::new(key.clone()).track_focus(&focus).disabled(!self.ready())
                .accessibility_label(hint.clone()).tooltip(move |_, cx| cx.new(|_| StatusHint(hint.clone(), forced)).into())
                .cursor_pointer().focus_visible(|s| s.underline()), self.form["pickedFolder"] == id, p)
                .rounded(px(12.)).w(px(222.)).max_w_full().h(px(64.)).flex_row().items_center().gap_3().p_2().text_left()
                .child(crate::sidebar::sized_entry_icon(true, 34.))
                .child(div().min_w_0().flex_1().flex().flex_col()
                    .child(div().truncate().text_size(type_px(17.)).child(name))
                    .child(studio::caption(&detail, p).truncate()));
            let button = button.when(id.starts_with("folder:"), |b| {
                let folder = id.to_owned();
                b.on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    this.open_folder_menu(&folder, shortcut, &focus, event.position, window, cx);
                }))
            });
            let focus = page_focus.clone();
            let button = button.when_some(destination(id), |b, folder| self.asset_destination(b, folder, cx)
                .drag_over::<drag::Drag>(|s, _, _, _| s.underline()))
                .on_click(cx.listener(move |this, event, window, cx| {
                    let mods = window.modifiers();
                    if this.ready() && !shortcut && target.starts_with("folder:") && (mods.control || mods.platform) {
                        this.form["assetIds"] = Value::Null;
                        this.form["pickedFolder"] = if this.form["pickedFolder"] == target { Value::Null } else { json!(target) };
                        this.reset_asset_editor();
                        cx.stop_propagation();
                        cx.notify();
                    } else if this.ready() && primary_activation(event) {
                        this.visit_asset_folder(&target);
                        window.focus(&focus, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }));
            let card = style::selection_feedback(button, key, self.wire.scope().epoch, self.ready(), 12., p, window, cx);
            cards = cards.child(card);
        }
        if !group.is_empty() { return path.child(cards); }
        path.child(div().id("asset-folders").w_full().max_h(px(144.)).smooth_y(window, cx, None).child(cards))
    }

    pub(super) fn library_media(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let selected = self.selected_assets();
        let ids = selected.clone();
        let maintenance = style::actions().child(self.action("rebuild-previews", if ids.is_empty() { "补齐预览" } else { "补齐所选预览" },
            window, cx, move |this, cx| this.send("previews.rebuild", if ids.is_empty() { json!({}) } else { json!({"ids":ids}) }, cx)));
        div().flex().flex_col().gap_2().child(maintenance).child(self.proxy_controls(&selected, window, cx))
    }

    pub(super) fn assets_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if !self.selected.is_empty() {
            let id = std::mem::take(&mut self.selected);
            self.target_asset(&id);
        }
        if let Some(folder) = self.form["assetFolder"].as_str()
            && studio::find(&self.data["assetFolders"], folder).is_none() {
            self.form["assetFolder"] = Value::Null;
        }
        if let Some(group) = self.form["assetGroup"].as_str()
            && studio::find(&self.data["assetTree"], group).is_none() {
            self.visit_asset_folder("");
        }
        let focus = window.use_keyed_state("asset-page-keys", cx, |_, cx| cx.focus_handle()).read(cx).clone();
        let mut tools = style::settings_surface(self.palette, cx).child(self.library_folders(&focus, window, cx));
        if self.form["assetGroup"].is_string() { return tools; }
        let selected = self.selected_assets();
        let page_focus = focus.clone();
        let mut page = div().track_focus(&focus)
            .capture_any_mouse_down(cx.listener(move |_, event: &gpui::MouseDownEvent, window, cx| {
                if event.button == gpui::MouseButton::Left && !page_focus.contains_focused(window, cx) { window.focus(&page_focus, cx); }
            }))
            .capture_key_down(cx.listener(Self::library_key)).w_full().min_w_0().flex().flex_col().flex_grow(1.).flex_shrink_0().gap_3()
            .children(self.asset_popup(selected.len(), window, cx))
            .children(self.folder_picker(window, cx));
        let area = self.asset_grid_area(window, cx);
        let (search, query) = self.directory_search("asset-search", "搜索名称、路径、目录和标签", window, cx);
        let assets = rows(&self.data["project"]["assets"]);
        if assets.is_empty() { return page.child(tools).child(area); }

        let open = self.form["assetBrowse"] == "assetTag";
        let active = open || self.form["assetTag"].is_string();
        let title = self.form["assetTag"].as_str().map_or_else(|| "标签".to_owned(), |tag| format!("标签 · {tag}"));
        let toggle = self.action("assetTag", &title, window, cx, move |this, _| {
            this.form["assetBrowse"] = if open { Value::Null } else { json!("assetTag") };
        });
        let filters = self.directory_kinds("assetKind", &[("", "全部"), ("image", "图像"), ("video", "视频"), ("audio", "音频")], window, cx)
            .child(studio::active(toggle, active, self.palette, window, cx).when(active, |b| b.underline())
                .gap_2().children(self.form["assetTag"].as_str().map(|tag| self.tag_dot(tag))));
        let facets = open.then(|| {
            let mut choices = style::actions().child(self.action("all-asset-values", "全部", window, cx, |this, _| {
                this.form["assetTag"] = Value::Null; this.form["assetBrowse"] = Value::Null;
            }));
            for tag in self.library_tags() {
                let choice = tag.to_owned();
                choices = choices.child(self.action(format!("assetTag:{tag}"), tag, window, cx, move |this, _| {
                    this.form["assetTag"] = json!(choice); this.form["assetBrowse"] = Value::Null;
                }).selected(self.form["assetTag"] == tag).gap_2().child(self.tag_dot(tag)));
            }
            (1, choices)
        });
        tools = tools.child(search).child(filters).children(motion::drawer("asset-filters", facets, self.palette, window, cx));
        let visible = matching_assets(&self.data, &self.form, &query);
        let mut actions = style::actions().child(format!("{} 项 · 已选 {}", visible.len(), selected.len()))
            .child(self.action("select-matching-assets", "全选结果", window, cx, move |this, _| {
                this.select_matching(&query);
            }));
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
        page = page.child(tools.child(actions));
        let detail = if self.form["assetPanel"] == "edit" && !selected.is_empty() {
            Some((0, self.asset_editor(&selected, window, cx)))
        } else if self.form["assetPanel"] == "references"
            && let Some(id) = self.form["assetReference"].as_str().or_else(|| selected.first().map(String::as_str)) {
            Some((1, self.asset_references(id, window, cx)))
        } else { None };
        page = page.children(motion::drawer("asset-details", detail, self.palette, window, cx));
        let owner = cx.weak_entity();
        let side = Grid::side(self.asset_grid.zoom);
        let grid = RowBand::squares(visible.len(), side, GAP, move |range, grid, window, cx| {
            owner.update(cx, |view, cx| {
                view.asset_grid.measured = Some((grid, visible.len(), view.scroll.offset().y));
                range.map(|i| view.asset_card(&view.data["project"]["assets"][visible[i]],
                    grid.bounds(i), window, cx)).collect()
            }).unwrap_or_default()
        });
        page.child(area.child(grid)).on_scroll(cx.listener(Self::asset_wheel))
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
    fn original_path_starts_at_project_directory() {
        let data = json!({"entry":{"file":"/home/example/创作/海风/film.oneiron"}});
        let linked = json!({"path":"assets/图像/浪.png","links":["video:a"]});
        assert_eq!(original_crumbs(&data, &linked), "海风 › assets › 图像");
        assert_eq!(original_crumbs(&data, &json!({"path":"assets/旧.png"})), "海风 › assets");
    }

    #[test]
    fn asset_search_combines_kind_exact_folder_tag_and_case_insensitive_query() {
        let data = json!({"assetFolders":[{"id":"video:v","name":"视频/远景"}],"project":{"assets":[
            {"kind":"video", "folder":"", "name":"Day 01.mov", "tags":["海边", "Wide Shot"], "links":["video:v"]}
        ]}});
        let mut form = json!({"assetFolder":"folder:", "assetTag":"海边", "assetKind":"video"});
        assert_eq!(matching_assets(&data, &form, "day"), [0]);
        assert_eq!(matching_assets(&data, &form, "wide shot"), [0]);
        form["assetFolder"] = json!("video:v");
        assert_eq!(matching_assets(&data, &form, "远景"), [0]);
        form["assetFolder"] = json!("folder:海边");
        assert!(matching_assets(&data, &form, "").is_empty());
        form["assetFolder"] = Value::Null;
        form["assetKind"] = json!("audio");
        assert!(matching_assets(&data, &form, "").is_empty());
    }
}
