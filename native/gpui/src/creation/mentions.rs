//! Inline project references. The original editor keeps focus and owns undo and IME.
use super::*;
use crate::controls::{RowBand, primary_activation};
use gpui::{AnyElement, Focusable, Keystroke, point};
use gpui_base::input::InputEvent;
use pion_native_dev::scroll::SmoothViewport;
use studio::{id, kind};

const HEIGHT: f32 = 196.;
const GAP: f32 = 12.;

struct Choice {
    title: String,
    detail: String,
    token: String,
    cover: Option<usize>,
}

pub(super) struct Picker {
    _keys: gpui::Subscription,
    key: String,
    input: Entity<TextareaState>,
    range: std::ops::Range<usize>,
    query: String,
    folder: Option<String>,
    paths_open: bool,
    images_only: bool,
    cast: bool,
    choices: Rc<Vec<Choice>>,
    columns: usize,
    active: usize,
    scroll: ScrollHandle,
}

fn trigger(text: &str, selection: std::ops::Range<usize>) -> Option<(std::ops::Range<usize>, String)> {
    if !selection.is_empty() { return None; }
    let before = text.get(..selection.start)?;
    let at = before.rfind('@')?;
    if before[..at].ends_with(|c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '@')) { return None; }
    let query = &before[at + 1..];
    if query.contains(|c: char| c.is_whitespace() || "【】〔〕，。！？,!?".contains(c)) { return None; }
    Some((at..selection.start, query.to_owned()))
}

pub(super) fn referenced(text: &str, id: &Value) -> bool {
    text.split("@【").skip(1).filter_map(|s| s.split_once('】')?.0.rsplit_once('#'))
        .any(|(_, key)| !key.is_empty() && label(id).starts_with(key))
}

fn entity_key<'a>(item: &'a Value, siblings: &[Value]) -> &'a str {
    let key = id(item);
    let short = key.get(..8).unwrap_or(key);
    if siblings.iter().any(|v| id(v) != key && id(v).starts_with(short)) { key } else { short }
}

fn mention_field(key: &str) -> Option<bool> {
    let cast = key == "image.prompt" || key.starts_with("node:") || key.starts_with("video:[");
    (cast || key.ends_with(":description") || key.contains(":value:")).then_some(cast)
}

fn images_only(project: &Value, key: &str) -> bool {
    key == "image.prompt" || key.strip_prefix("node:").is_some_and(|node|
        studio::find(&project["nodes"], node).is_some_and(|n| kind(n) == "image"))
}

fn drop_tokens(project: &Value, ids: &[String], pictures: bool) -> String {
    let assets = rows(&project["assets"]);
    let tokens: BTreeMap<_, _> = choices(project, "", pictures, false, None).into_iter()
        .filter_map(|item| Some((id(&assets[item.cover?]), item.token))).collect();
    let mut result = String::new();
    for key in ids {
        if let Some(token) = tokens.get(key.as_str()) { result.push_str(token); result.push(' '); }
    }
    result
}

#[test]
fn dropped_assets_use_global_ids_in_drag_order() {
    let project = json!({"assets":[{"id":"12345678a","name":"海","kind":"image"},{"id":"12345678b","name":"风","kind":"audio"}]});
    let ids = ["12345678b".to_owned(), "12345678a".to_owned()];
    assert_eq!(drop_tokens(&project, &ids, false), "@【风#12345678b】 @【海#12345678a】 ");
    assert_eq!(drop_tokens(&project, &ids, true), "@【海#12345678a】 ");
}

fn choices(project: &Value, query: &str, images_only: bool, cast: bool, folder: Option<&str>) -> Vec<Choice> {
    let assets = rows(&project["assets"]);
    let query = query.to_lowercase();
    let matches = |s: &str| s.to_lowercase().contains(&query);
    let mut items = Vec::new();
    let mut prefixes = BTreeMap::new();
    for a in assets {
        let key = id(a);
        *prefixes.entry(key.get(..8).unwrap_or(key)).or_insert(0) += 1;
    }
    for (i, asset) in assets.iter().enumerate() {
        if images_only && kind(asset) != "image" { continue; }
        if folder.is_some_and(|key| !assets::in_folder(asset, key)) { continue; }
        let name = asset["name"].as_str().unwrap_or_else(|| assets::file_name(asset));
        let folder = label(&asset["folder"]);
        if !matches(name) && !matches(assets::file_name(asset)) && !matches(folder)
            && !rows(&asset["tags"]).iter().any(|t| matches(label(t))) { continue; }
        let key = id(asset);
        let short = key.get(..8).unwrap_or(key);
        let short = if prefixes[short] == 1 { short } else { key };
        let detail = format!("{} · {folder}  #{short}", images::media_title(kind(asset)));
        let title = name.replace(['【','】','\n','\r'], " ");
        items.push(Choice { token: format!("@【{title}#{short}】"), title, detail, cover: Some(i) });
    }
    if cast {
        let mut linked = Vec::new();
        for entity in rows(&project["entities"]) {
            let name = label(&entity["name"]);
            let key = entity_key(entity, rows(&project["entities"]));
            let local = folder.is_some_and(|key| rows(&entity["links"]).iter().any(|v| v == key));
            if folder.is_some() && !local { continue; }
            let ty = studio::find(&project["types"], label(&entity["typeId"])).map_or("实体", |t| label(&t["name"]));
            for (index, look) in std::iter::once(entity).chain(rows(&entity["variants"])).enumerate() {
                let title = if index == 0 { name.to_owned() } else { format!("{name}·{}", label(&look["name"])) };
                if !matches(&title) { continue; }
                let cover = entities::featured_image(&project["assets"], entity, look)
                    .and_then(|image| assets.iter().position(|a| a["id"] == image["id"]));
                let detail = format!("{}{}{}", if local { "↗ 当前目录 · " } else { "" }, ty, if index > 0 { " · 变体" } else { "" });
                let list = if local { &mut linked } else { &mut items };
                let suffix = if index == 0 { String::new() } else { format!("/{}", entity_key(look, rows(&entity["variants"]))) };
                let caption = title.replace(['〔', '〕', '\n', '\r', '@'], " ");
                list.push(Choice { token: format!("@〔{caption}#{key}{suffix}〕"), title, detail, cover });
            }
        }
        items.splice(..0, linked);
    }
    items
}

#[cfg(test)]
#[test]
fn references_search_all_folders_and_leave_caret_context_intact() {
    let p = json!({"assets":[{"id":"12345678-a","name":"风","kind":"audio","folder":"视频/雨"},
        {"id":"12345678-b","name":"风","kind":"image","folder":"画布/林","tags":["晴"]}],
        "entities":[{"id":"actor","name":"小满","variants":[{"id":"night","name":"夜"}]}]});
    let all = choices(&p, "", false, true, None);
    assert_eq!(all.len(), 4);
    assert_eq!(all[3].token, "@〔小满·夜#actor/night〕");
    let mut linked = p.clone();
    linked["entities"][0]["links"] = json!(["video:a", "image"]);
    assert_eq!(choices(&linked, "", true, true, Some("image"))[0].token, "@〔小满#actor〕");
    assert_eq!(choices(&linked, "", false, true, Some("video:a"))[1].token, "@〔小满·夜#actor/night〕");
    linked["assets"][0]["folderId"] = json!("video:a");
    linked["assets"][1]["links"] = json!(["video:a"]);
    assert_eq!(choices(&linked, "", false, true, Some("video:a")).len(), 4);
    assert_eq!(choices(&linked, "风", true, true, Some("video:a"))[0].token, all[1].token);
    assert!(choices(&linked, "", false, true, Some("canvas:b")).is_empty());
    assert_eq!(choices(&linked, "", false, true, None).len(), 4);
    let photos = choices(&p, "晴", true, true, None);
    assert_eq!(photos.len(), 1);
    assert!(referenced(&photos[0].token, &p["assets"][1]["id"]));
    assert!(!referenced(&photos[0].token, &p["assets"][0]["id"]));
    assert_eq!(trigger("🌊@风后", 8..8), Some((4..8, "风".into())));
    assert!(trigger("x@y", 3..3).is_none());
    assert!(trigger("@风", 1..4).is_none());
    assert!(trigger("@【风#abc】 ", 16..16).is_none());
}

impl CreationPanel {
    pub(super) fn mention_drop(&self, body: Div, key: &str, input: Entity<TextareaState>, cx: &Context<Self>) -> Div {
        if mention_field(key).is_none() { return body; }
        let key = key.to_owned();
        self.receive_assets(body, cx, move |this, ids, _, window, cx| {
            if this.bodies.get(&key) != Some(&input) { return; }
            let project = &this.data["project"];
            let tokens = drop_tokens(project, ids, images_only(project, &key));
            if tokens.is_empty() { return; }
            this.mention = None;
            input.update(cx, |editor, cx| {
                if editor.marked_text_range(window, cx).is_some() { return; }
                let text = editor.value();
                let selection = editor.selected_range();
                let range = trigger(&text, selection.clone()).map_or(selection, |(range, _)| range);
                let utf16 = |i| text[..i].encode_utf16().count();
                window.focus(&editor.focus_handle(cx), cx);
                editor.replace_text_in_range(Some(utf16(range.start)..utf16(range.end)), &tokens, window, cx);
            });
        })
    }

    pub(super) fn watch_mentions(key: &str, input: &Entity<TextareaState>, window: &Window, cx: &mut Context<Self>) {
        let Some(cast) = mention_field(key) else { return };
        let host = window.window_handle();
        let key = key.to_owned();
        cx.subscribe(input, move |this, input, event: &InputEvent, cx| {
            if !matches!(event, InputEvent::Change) || this.bodies.get(&key) != Some(&input) { return; }
            let editor = input.read(cx);
            let current = trigger(&editor.value(), editor.selected_range());
            let previous = this.mention.take();
            if let Some((range, query)) = current {
                let project = &this.data["project"];
                let images_only = images_only(project, &key);
                let folder = previous.as_ref().filter(|m| m.input == input && m.range.start == range.start)
                    .map_or_else(|| this.asset_folder(), |m| m.folder.clone());
                let choices = Rc::new(choices(project, &query, images_only, cast, folder.as_deref()));
                let owner = cx.weak_entity();
                let keys = cx.intercept_keystrokes(move |event, window, cx| {
                    if window.window_handle() == host {
                        let _ = owner.update(cx, |view, cx| view.mention_key(&event.keystroke, window, cx));
                    }
                });
                this.mention = Some(Picker { _keys: keys, key: key.clone(), input, range, query, folder, paths_open: false,
                    images_only, cast, choices, columns: 1, active: 0, scroll: Default::default() });
            }
            if previous.is_some() || this.mention.is_some() { cx.notify(); }
        }).detach();
    }

    fn visit_mention_folder(&mut self, folder: Option<String>, cx: &mut Context<Self>) {
        let Some(m) = self.mention.as_mut() else { return };
        m.choices = Rc::new(choices(&self.data["project"], &m.query, m.images_only, m.cast, folder.as_deref()));
        m.folder = folder;
        m.paths_open = false;
        m.active = 0;
        m.scroll.set_offset(Default::default());
        cx.notify();
    }

    fn insert_mention(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.mention.take() else { return };
        cx.notify();
        let Some(item) = picker.choices.get(index) else { return };
        if self.bodies.get(&picker.key) != Some(&picker.input) { return; }
        picker.input.update(cx, |editor, cx| {
            let text = editor.value();
            if editor.marked_text_range(window, cx).is_some() || trigger(&text, editor.selected_range()) != Some((picker.range.clone(), picker.query)) { return; }
            let utf16 = |i| text[..i].encode_utf16().count();
            window.focus(&editor.focus_handle(cx), cx);
            editor.replace_text_in_range(Some(utf16(picker.range.start)..utf16(picker.range.end)), &format!("{} ", item.token), window, cx);
        });
    }

    fn mention_key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.mention.as_mut() else { return };
        if key.modifiers.modified() || key.modifiers.shift
            || !m.input.focus_handle(cx).is_focused(window) || m.input.update(cx, |i,cx| i.marked_text_range(window,cx).is_some()) { return; }
        let editor = m.input.read(cx);
        if editor.selected_range() != (m.range.end..m.range.end) {
            self.mention = None;
            cx.notify();
            return;
        }
        let key = key.key.as_str();
        let stride = m.columns as isize;
        match key {
            "escape" if m.paths_open => m.paths_open = false,
            "escape" => self.mention = None,
            "enter" | "tab" if !m.choices.is_empty() => { let index = m.active; self.insert_mention(index, window, cx); }
            "left" | "right" | "up" | "down" if !m.choices.is_empty() => {
                let step = match key { "left" => -1, "right" => 1, "up" => -stride, _ => stride };
                m.active = m.active.saturating_add_signed(step).min(m.choices.len() - 1);
                let top = (window.pixel_snap(px(HEIGHT)) + window.pixel_snap(px(GAP))) * (m.active / m.columns) as f32;
                let height = m.scroll.bounds().size.height;
                let y = (-m.scroll.offset().y).min(top).max(top + px(HEIGHT).min(height) - height);
                m.scroll.set_offset(point(px(0.), -y));
            }
            _ => return,
        }
        window.prevent_default(); cx.stop_propagation(); cx.notify();
    }

    pub(super) fn mention_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.mention.as_mut()?;
        if !self.enabled || self.bodies.get(&m.key) != Some(&m.input) || !m.input.focus_handle(cx).is_focused(window) {
            self.mention = None;
            return None;
        }
        let viewport = window.viewport_size();
        let width = (viewport.width.as_f32() - 32.).clamp(1., 960.);
        let cols = (((width - 32. + GAP) / 222.) as usize).clamp(1, 4);
        m.columns = cols;
        let active = m.active;
        let items = m.choices.clone();
        let count = items.len();
        let folder = m.folder.clone();
        let paths_open = m.paths_open;
        let paths_height = if paths_open { (viewport.height.as_f32() * 0.25).clamp(44., 152.) } else { 0. };
        let extra = if paths_open { paths_height + GAP } else { 0. };
        let height = (viewport.height.as_f32() - 166. - extra).clamp(1., (HEIGHT + GAP) * count.div_ceil(cols).clamp(1, 3) as f32 - GAP);
        let p = self.palette;
        let (shell, layer) = studio::floating("creation-mentions", p, window, cx);
        let heading = if m.cast {
            "引用实体或素材"
        } else { "引用素材" };
        let title = format!("{heading}  ·  {count}    @{}", m.query);
        let mut grid = div().id("mention-grid").w_full().h(px(height)).flex().flex_col().smooth_y(window, cx, Some(&m.scroll));
        if items.is_empty() { grid = grid.child(studio::caption("没有匹配项", p)); }
        else {
            let owner = cx.weak_entity();
            let layer = layer.clone();
            grid = grid.child(RowBand::new(count.div_ceil(cols), HEIGHT, GAP, move |range, grid, window, cx| {
                owner.update(cx, |view, cx| {
                    let width = (grid.bounds(0).size.width.as_f32() - GAP * (cols - 1) as f32) / cols as f32;
                    range.map(|row| {
                        let mut line = div().size_full().flex().gap(px(GAP));
                        for i in row * cols..((row + 1) * cols).min(count) {
                            let item = &items[i];
                            let asset = item.cover.and_then(|n| rows(&view.data["project"]["assets"]).get(n));
                            let mut media = studio::media_well().h(px(122.));
                            if let Some(a) = asset {
                                media = if !label(&a["thumbnail"]).is_empty() { media.child(view.thumb(label(&a["thumbnail"]), (width - 22.).max(1.), 120.)) }
                                    else if !rows(&a["waveform"]).is_empty() { media.child(assets::waveform(rows(&a["waveform"]), p.colors().text, 66.)) }
                                    else { media.child(images::media_title(kind(a)).to_owned()) };
                            } else { media = media.child("@"); }
                            let key = ElementId::from(format!("mention-{i}"));
                            let button = style::selection_card(Button::new(key.clone()).focusable(false).cursor_pointer()
                                .accessibility_label(item.title.clone()), active == i, p).w(px(width)).h_full().p_2().text_left();
                            let (button, lift) = style::feedback(button, key, view.wire.scope().epoch, true, p, window, cx);
                            let source = items.clone();
                            let button = style::Projected(button.relative().children(layer.as_ref().map(|g| g(15., lift))))
                                .child(media).child(div().w_full().truncate().text_size(type_px(18.)).when(i == active, |d| d.underline())
                                    .text_color(style::hover_ink(p, if i == active { p.selection_ink() } else { p.colors().text }, lift)).child(item.title.clone()))
                                .child(studio::caption(&item.detail, p).w_full().truncate())
                                .on_click(cx.listener(move |this, event, window, cx| {
                                    if primary_activation(event) && this.mention.as_ref().is_some_and(|m| Rc::ptr_eq(&m.choices, &source)) {
                                        this.insert_mention(i, window, cx);
                                    }
                                }));
                            line = line.child(button);
                        }
                        line.into_any_element()
                    }).collect()
                }).unwrap_or_default()
            }));
        }
        let folders: Vec<_> = assets::folder_titles(&self.data).collect();
        let name = folders.iter().find(|(id, _)| Some(*id) == folder.as_deref())
            .map(|(_, title)| title.replacen('/', " › ", 1)).unwrap_or_else(|| "切换目录".into());
        let path_button = |key: ElementId, title: String, window: &mut Window, cx: &mut App| {
            let button = self.floating_action(key, title, true, &layer, window, cx);
            style::Projected(button.0.focusable(false)).min_w_0().max_w_full().truncate()
        };
        let root = path_button("mention-root".into(), "全局素材库".into(), window, cx)
            .flex_none().selected(folder.is_none())
            .on_click(cx.listener(|this, _, _, cx| this.visit_mention_folder(None, cx)));
        let current = path_button("mention-folder".into(), format!("{name} {}", if paths_open { "▴" } else { "▾" }),
            window, cx).aria_expanded(paths_open)
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(m) = &mut this.mention { m.paths_open = !m.paths_open; cx.notify(); }
            }));
        let path = div().w_full().flex().items_center().gap_2().child(root).child("›").child(current);
        let mut panel = shell.w(px(width)).child(studio::heading(&title).truncate()).child(path);
        if paths_open {
            let mut options = style::actions().w_full();
            for (id, title) in folders {
                let target = id.to_owned();
                let active = folder.as_deref() == Some(id);
                let title = if active { format!("✓ {title}") } else { title };
                options = options.child(path_button(format!("mention-path:{id}").into(), title, window, cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.visit_mention_folder(Some(target.clone()), cx))));
            }
            panel = panel.child(div().id("mention-folders").w_full().h(px(paths_height))
                .smooth_y(window, cx, None).child(options));
        }
        let panel = panel.child(grid)
            .on_mouse_down(gpui::MouseButton::Left, |_, window, _| window.prevent_default())
            .on_mouse_down_out(cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| { this.mention = None; cx.notify(); }));
        Some(motion::popup(panel, point((viewport.width - px(width)) / 2., ((viewport.height - px(height + 122. + extra)) / 2.).max(px(0.))), p, window, cx))
    }
}
