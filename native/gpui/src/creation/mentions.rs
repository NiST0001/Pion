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
    if query.contains(|c: char| c.is_whitespace() || "【】，。！？,!?".contains(c)) { return None; }
    Some((at..selection.start, query.to_owned()))
}

pub(super) fn referenced(text: &str, id: &Value) -> bool {
    text.split("@【").skip(1).filter_map(|s| s.split_once('】')?.0.rsplit_once('#'))
        .any(|(_, key)| !key.is_empty() && label(id).starts_with(key))
}

fn choices(project: &Value, query: &str, images_only: bool, cast: bool) -> Vec<Choice> {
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
        for entity in rows(&project["entities"]) {
            let name = label(&entity["name"]);
            for (index, look) in std::iter::once(entity).chain(rows(&entity["variants"])).enumerate() {
                let title = if index == 0 { name.to_owned() } else { format!("{name}·{}", label(&look["name"])) };
                if !matches(&title) { continue; }
                let cover = look.get("coverId").or_else(|| entity.get("coverId"))
                    .and_then(|key| assets.iter().position(|a| a["id"] == *key));
                items.push(Choice { token: format!("@{title}"), title, detail: "实体 / 变体".into(), cover });
            }
        }
    }
    items
}

#[cfg(test)]
#[test]
fn references_search_all_folders_and_leave_caret_context_intact() {
    let p = json!({"assets":[{"id":"12345678-a","name":"风","kind":"audio","folder":"视频/雨"},
        {"id":"12345678-b","name":"风","kind":"image","folder":"画布/林","tags":["晴"]}],
        "entities":[{"name":"小满","variants":[{"name":"夜"}]}]});
    let all = choices(&p, "", false, true);
    assert_eq!(all.len(), 4);
    assert_eq!(all[3].token, "@小满·夜");
    let photos = choices(&p, "晴", true, true);
    assert_eq!(photos.len(), 1);
    assert!(referenced(&photos[0].token, &p["assets"][1]["id"]));
    assert!(!referenced(&photos[0].token, &p["assets"][0]["id"]));
    assert_eq!(trigger("🌊@风后", 8..8), Some((4..8, "风".into())));
    assert!(trigger("x@y", 3..3).is_none());
    assert!(trigger("@风", 1..4).is_none());
    assert!(trigger("@【风#abc】 ", 16..16).is_none());
}

impl CreationPanel {
    pub(super) fn watch_mentions(key: &str, input: &Entity<TextareaState>, window: &Window, cx: &mut Context<Self>) {
        let cast = key == "image.prompt" || key.starts_with("node:") || key.starts_with("video:[");
        if !cast && !key.ends_with(":description") && !key.contains(":value:") { return; }
        let host = window.window_handle();
        let key = key.to_owned();
        cx.subscribe(input, move |this, input, event: &InputEvent, cx| {
            if !matches!(event, InputEvent::Change) || this.bodies.get(&key) != Some(&input) { return; }
            let editor = input.read(cx);
            let current = trigger(&editor.value(), editor.selected_range());
            let showing = this.mention.take().is_some();
            if let Some((range, query)) = current {
                let project = &this.data["project"];
                let images_only = key == "image.prompt" || key.strip_prefix("node:").is_some_and(|node|
                    studio::find(&project["nodes"], node).is_some_and(|n| kind(n) == "image"));
                let choices = Rc::new(choices(project, &query, images_only, cast));
                let owner = cx.weak_entity();
                let keys = cx.intercept_keystrokes(move |event, window, cx| {
                    if window.window_handle() == host {
                        let _ = owner.update(cx, |view, cx| view.mention_key(&event.keystroke, window, cx));
                    }
                });
                this.mention = Some(Picker { _keys: keys, key: key.clone(), input, range, query, choices, columns: 1, active: 0, scroll: Default::default() });
            }
            if showing || this.mention.is_some() { cx.notify(); }
        }).detach();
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
        let height = (viewport.height.as_f32() - 116.).clamp(1., (HEIGHT + GAP) * count.div_ceil(cols).clamp(1, 3) as f32 - GAP);
        let p = self.palette;
        let (shell, layer) = studio::floating("creation-mentions", p, window, cx);
        let title = format!("引用素材  ·  {count}    @{}", m.query);
        let mut grid = div().id("mention-grid").w_full().h(px(height)).flex().flex_col().smooth_y(window, cx, Some(&m.scroll));
        if items.is_empty() { grid = grid.child(studio::caption("没有匹配的素材", p)); }
        else {
            let owner = cx.weak_entity();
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
                                .child(media).child(div().w_full().truncate().text_size(px(18.)).when(i == active, |d| d.underline())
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
        let panel = shell.w(px(width)).child(studio::heading(&title).truncate()).child(grid)
            .on_mouse_down(gpui::MouseButton::Left, |_, window, _| window.prevent_default())
            .on_mouse_down_out(cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| { this.mention = None; cx.notify(); }));
        Some(motion::popup(panel, point((viewport.width - px(width)) / 2., (viewport.height - px(height + 72.)) / 2.), p, window, cx))
    }
}
