//! Shared video and node canvas browser. Only visible video cards request timeline posters.
use pion_native_dev::scroll::SmoothViewport;
use super::*;
use crate::controls::{RowBand, StatusHint, primary_activation};
use gpui::{AnyElement, EntityId, FocusHandle, Focusable, FontWeight, KeyDownEvent, point};

const SEARCH: &str = "video-catalog-search";
const HEIGHT: f32 = 184.;
const HEADER: f32 = 132.;
const GAP: f32 = 12.;

use studio::Surface;
use crate::creation::nodes::CanvasEdit;

pub(super) struct Catalog {
    trigger: FocusHandle,
    editor: EntityId,
    query: String,
    matches: Rc<[usize]>,
    active: usize,
    columns: usize,
    row_height: f32,
    scroll: ScrollHandle,
    posters: BTreeMap<String, String>,
    edit: Option<CanvasEdit>,
}

impl VideoState {
    pub(in crate::creation) fn browsing(&self) -> bool { self.catalog.is_some() }

    pub(in crate::creation) fn poster_reply(&mut self, editor: EntityId, key: String, path: Option<&str>) {
        if let Some(catalog) = self.catalog.as_mut().filter(|c| c.editor == editor) {
            catalog.posters.insert(key, path.unwrap_or_default().to_owned());
        }
    }
}

// The existing asset preview can be shown immediately. The saved timeline supplies the final still.
fn poster_source(seq: &Value) -> Result<Option<&str>, &'static str> {
    if let Some(cover) = seq["coverId"].as_str().filter(|s| !s.is_empty()) { return Ok(Some(cover)); }
    if !rows(&seq["compositions"]).is_empty() { return Ok(None); }
    let mut empty = "空时间线";
    let mut first = None;
    for lane in rows(&seq["tracks"]) {
        if audio(lane) {
            if empty == "空时间线" && blocks(lane).next().is_some() { empty = "仅音频"; }
            continue;
        }
        for block in blocks(lane) {
            empty = "暂无画面";
            if lane["hidden"] == true || block["hidden"] == true { continue; }
            let source = if !ai(block) { block["assetId"].as_str() }
                else if block["preview"] != true && block["selectedId"].is_string() { block["selectedId"].as_str() }
                else { block["frames"][0]["assetId"].as_str() };
            if let Some(asset) = source && first.is_none_or(|(at, _)| start(block) < at) {
                first = Some((start(block), asset));
            }
        }
    }
    first.map(|(_, asset)| Some(asset)).ok_or(empty)
}

impl Catalog {
    fn layout(&mut self, entries: &[Value], current: &str, query: String, canvas: bool, window: &Window) -> (f32, f32) {
        let viewport = window.viewport_size();
        let scale = if canvas { 1. } else { 2. };
        let natural = (20. + 240. * entries.len().min(4) as f32).max(340.);
        let width = (viewport.width.as_f32() - 32.).clamp(1., natural * scale);
        let columns = (((width - 32. + GAP) / (176. * scale + GAP)).floor() as usize).clamp(1, entries.len().clamp(1, 4));
        // Double the whole video popup in both axes. Keep the controls at their normal size.
        let rows = entries.len().div_ceil(columns).clamp(1, 3) as f32;
        let gaps = (rows - 1.) * GAP;
        let target = (HEADER + rows * HEIGHT + gaps) * scale - HEADER;
        let height = (viewport.height.as_f32() - HEADER - 36.).clamp(1., target);
        let row_height = ((target - gaps) / rows).min(height).max(HEIGHT);
        if self.columns == 0 || self.query != query {
            self.matches = entries.iter().enumerate().filter(|(_, s)| query.is_empty()
                || label(&s["name"]).to_lowercase().contains(&query) || id(s).to_lowercase().contains(&query))
                .map(|(i, _)| i).collect();
            self.active = if query.is_empty() {
                self.matches.iter().position(|&i| id(&entries[i]) == current).unwrap_or(0)
            } else { 0 };
            self.query = query;
        } else if self.columns == columns && self.row_height == row_height { return (width, height); }
        self.columns = columns;
        self.row_height = row_height;
        let top = self.row_top(window);
        self.scroll.set_offset(point(px(0.), -(top - px((height - row_height) / 2.)).max(px(0.))));
        (width, height)
    }

    fn row_top(&self, window: &Window) -> gpui::Pixels {
        (window.pixel_snap(px(self.row_height)) + window.pixel_snap(px(GAP))) * (self.active / self.columns) as f32
    }

    fn navigate(&mut self, step: isize, window: &Window) {
        self.active = self.active.saturating_add_signed(step).min(self.matches.len().saturating_sub(1));
        let top = self.row_top(window);
        let height = self.scroll.bounds().size.height;
        let offset = (-self.scroll.offset().y).min(top).max(top + px(self.row_height).min(height) - height);
        self.scroll.set_offset(point(px(0.), -offset));
    }
}

impl CreationPanel {
    pub(super) fn open_catalog(&mut self, trigger: FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        self.picker.retire();
        self.video.stop();
        self.fields.remove(SEARCH);
        let hint = if self.page == CreationPage::Nodes {
            self.board.cancel();
            "搜索画布名称或 ID"
        } else { "搜索视频名称或 ID" };
        let search = self.search_input(SEARCH, hint, window, cx);
        self.video.catalog = Some(Catalog { trigger, editor: search.entity_id(), query: String::new(), edit: None,
            matches: Rc::default(), active: 0, columns: 0, row_height: 0., scroll: ScrollHandle::new(), posters: BTreeMap::new() });
        search.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub(in crate::creation) fn edit_canvas(&mut self, edit: Option<CanvasEdit>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(catalog) = self.video.catalog.as_mut() else { return };
        catalog.edit = edit.clone();
        if let Some(edit) = edit { self.focus_canvas_form(&edit, window, cx); }
        else {
            self.fields.remove(CanvasEdit::FIELD);
            self.fields[SEARCH].focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    pub(in crate::creation) fn close_catalog(&mut self, editor: EntityId, restore: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(catalog) = self.video.catalog.take_if(|c| c.editor == editor) else { return };
        self.fields.remove(SEARCH);
        if catalog.edit.is_some() { self.fields.remove(CanvasEdit::FIELD); }
        if restore { window.focus(&catalog.trigger, cx); }
        cx.notify();
    }

    fn choose_entry(&mut self, editor: EntityId, key: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready() || self.video.catalog.as_ref().is_none_or(|c| c.editor != editor) { return; }
        self.close_catalog(editor, true, window, cx);
        if self.page == CreationPage::Nodes { self.choose_canvas(&key, cx); return; }
        self.selected = key;
        self.video.format = false;
        self.sync_video_position();
    }

    fn catalog_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(catalog) = self.video.catalog.as_mut() else { return };
        let search = &self.fields[SEARCH];
        if event.keystroke.modifiers != Default::default()
            || event.keystroke.key != "escape" && !search.focus_handle(cx).is_focused(window)
            || search.update(cx, |s, cx| s.marked_text_range(window, cx).is_some()) { return; }
        let editor = catalog.editor;
        let columns = if catalog.query.is_empty() { catalog.columns as isize } else { 1 };
        match event.keystroke.key.as_str() {
            "escape" => self.close_catalog(editor, true, window, cx),
            "enter" => if let Some(&i) = catalog.matches.get(catalog.active) {
                let list = if self.page == CreationPage::Nodes { "nodeCanvases" } else { "sequences" };
                let key = id(&self.data["project"][list][i]).to_owned();
                self.choose_entry(editor, key, window, cx);
            },
            "up" => catalog.navigate(-columns, window),
            "down" => catalog.navigate(columns, window),
            "left" if catalog.query.is_empty() => catalog.navigate(-1, window),
            "right" if catalog.query.is_empty() => catalog.navigate(1, window),
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    pub(in crate::creation) fn catalog_selector(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let canvas = self.page == CreationPage::Nodes;
        let (kind, key) = if canvas { ("画布", "node-canvases") } else { ("视频", "video-sequences") };
        let focus = window.use_keyed_state((ElementId::from(key), "focus"), cx, |_, cx| cx.focus_handle().tab_stop(true)).read(cx).clone();
        let trigger = focus.clone();
        let button = style::action_on(None, key, format!("{name}  ▾"), self.ready(), self.wire.scope().epoch,
            self.palette, window, cx).0.track_focus(&focus).h(px(34.)).px(px(12.)).min_w_0().max_w_full().truncate()
            .text_size(type_px(17.)).font_weight(FontWeight::SEMIBOLD).accessibility_label(format!("选择{kind}，当前为{name}"))
            .selected(self.video.catalog.is_some()).on_click(cx.listener(move |this, event, window, cx| {
                if this.ready() && primary_activation(event) && !this.settings_composing(window, cx) {
                    this.open_catalog(trigger.clone(), window, cx);
                    cx.stop_propagation();
                }
            }));
        let selector = div().min_w_0().max_w_full().max_w(px(220.)).child(style::Projected(button))
            .children(self.catalog_panel(window, cx));
        if !canvas { return selector; }
        let new = style::action_on(None, "new-canvas", "＋ 画布", self.ready(), self.wire.scope().epoch, self.palette, window, cx)
            .h(px(34.)).px_2().text_size(type_px(16.)).accessibility_label("新建画布")
            .on_click(cx.listener(move |this, event, window, cx| {
                if this.ready() && primary_activation(event) && !this.settings_composing(window, cx) {
                    this.open_catalog(focus.clone(), window, cx);
                    this.edit_canvas(Some(CanvasEdit::New), window, cx);
                    cx.stop_propagation();
                }
            }));
        style::actions().min_w_0().gap_1().child(selector).child(new)
    }

    fn catalog_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let catalog = self.video.catalog.as_ref()?;
        if let Some(edit) = &catalog.edit {
            return Some(self.canvas_form(edit.clone(), catalog.editor, window, cx));
        }
        let canvas = self.page == CreationPage::Nodes;
        let (kind, entries, current) = if canvas {
            ("画布", rows(&self.data["project"]["nodeCanvases"]), &self.board.canvas)
        } else { ("视频", rows(&self.data["project"]["sequences"]), &self.video.sequence) };
        let catalog = self.video.catalog.as_mut()?;
        let search = &self.fields[SEARCH];
        let viewport = window.viewport_size();
        let (width, height) = catalog.layout(entries, current, search.read(cx).value().trim().to_lowercase(), canvas, window);
        let row_height = catalog.row_height;
        let columns = catalog.columns;
        let editor = catalog.editor;
        let matches = catalog.matches.clone();
        let count = matches.len();
        let total = entries.len();
        let title = if catalog.query.is_empty() { format!("选择{kind}  ·  {total}") } else { format!("选择{kind}  ·  {count} / {total}") };
        let active = catalog.active;
        let scroll = catalog.scroll.clone();
        let p = self.palette;
        let (panel, option) = studio::floating("video-catalog", p, window, cx);
        let key = ElementId::from("video-catalog-close");
        let close = Button::new(key.clone()).w(px(32.)).h(px(32.)).flex().items_center().justify_center().rounded_full()
            .cursor_pointer().accessibility_label(format!("关闭{kind}选择")).focus_visible(|s| s.underline());
        let (close, lift) = style::feedback(close, key, self.wire.scope().epoch, true, p, window, cx);
        let close = style::Projected(close.relative().children(option.as_ref().map(|layer| layer(16., lift))))
            .text_color(style::hover_ink(p, p.colors().text, lift)).text_size(px(22.)).child("×").on_click(cx.listener(move |this, _, window, cx| this.close_catalog(editor, true, window, cx)));
        let toolbar = div().w_full().flex().gap_2().items_center().child(studio::heading(&title).flex_1().truncate())
            .when(canvas, |d| d.child(self.project_button("catalog-new-canvas", "新建画布", &option, window, cx,
                |this, window, cx| this.edit_canvas(Some(CanvasEdit::New), window, cx)).h(px(32.)).px_2().text_size(type_px(15.))))
            .child(close);
        let mut body = panel.w(px(width)).child(toolbar)
            .child(style::input_with(search, p, None))
            .on_mouse_down_out(cx.listener(move |this, _: &gpui::MouseDownEvent, window, cx| {
                this.close_catalog(editor, canvas, window, cx);
                // Dismissing the browser should not start a drag on the canvas or reopen the trigger.
                if canvas { window.prevent_default(); cx.stop_propagation(); }
            }))
            .capture_key_down(cx.listener(Self::catalog_key));
        let grid = div().id("video-catalog-list").w_full().h(px(height)).flex().flex_col().smooth_y(window, cx, Some(&scroll));
        if count == 0 {
            body = body.child(grid.items_center().justify_center().child(studio::caption(&format!("没有匹配的{kind}"), p)));
        } else {
            let owner = cx.weak_entity();
            let band = RowBand::new(count.div_ceil(columns), row_height, GAP, move |range, grid, window, cx| {
                owner.update(cx, |view, cx| {
                    // Recompute demand after every reply. Scrolling away never queues an offscreen page.
                    if !canvas && !range.is_empty() && !view.hover.wire.busy() && let Some(catalog) = &view.video.catalog {
                        let visible = &matches[range.start * columns..(range.end * columns).min(count)];
                        let mut videos = visible.iter().map(|&i| &view.data["project"]["sequences"][i]);
                        if let Some(seq) = videos.find(|s| !catalog.posters.contains_key(id(s)) && poster_source(s).is_ok()) {
                            let key = id(seq).to_owned();
                            cx.defer_in(window, move |view, _, cx| {
                                if view.ready() && view.video.catalog.as_ref().is_some_and(|c| c.editor == editor) {
                                    view.request_poster(editor, key, cx);
                                }
                            });
                        }
                    }
                    let width = (grid.bounds(0).size.width.as_f32() - (columns - 1) as f32 * GAP) / columns as f32;
                    range.map(|row| {
                        let mut line = div().size_full().flex().gap(px(GAP));
                        for i in row * columns..((row + 1) * columns).min(count) {
                            line = line.child(view.catalog_card(matches[i], i == active, width, editor, &option, window, cx));
                        }
                        line.into_any_element()
                    }).collect()
                }).unwrap_or_default()
            });
            body = body.child(grid.child(band));
        }
        let origin = point((viewport.width - px(width)) / 2., (viewport.height - px(height + HEADER)) / 2.);
        Some(motion::popup(body, origin, p, window, cx))
    }

    fn video_cover(&self, seq: &Value) -> (Div, String, String) {
        let p = self.palette;
        let time = timeline::Clock::new(seq).non_drop(extent(seq));
        let size = format!("{}×{}", frame(&seq["width"]), frame(&seq["height"]));
        let poster = self.video.catalog.as_ref().and_then(|c| c.posters.get(id(seq)));
        let source = poster_source(seq);
        let fallback = || source.ok().flatten().and_then(|key| find(&self.data["project"]["assets"], key))
            .and_then(|a| a["thumbnail"].as_str()).unwrap_or_default();
        let path = poster.map_or_else(fallback, String::as_str);
        let preview = studio::media_well().flex_1().min_h_0();
        let preview = if path.is_empty() {
            let hint = source.err().or_else(|| poster.map(|_| "暂无画面"));
            preview.gap_2().child(studio::pixel_mark(true, p, 5)).children(hint.map(|text| studio::caption(text, p)))
        } else {
            use gpui::{ObjectFit, StyledImage, img};
            preview.child(img(std::path::Path::new(path)).absolute().inset_0().size_full().object_fit(ObjectFit::Contain))
        };
        let preview = preview.when(!path.is_empty(), |d| d.child(div().absolute().right(px(5.)).bottom(px(4.))
            .px(px(5.)).rounded(px(4.)).bg(gpui::rgba(0x000000b0)).text_color(rgb(0xffffff))
            .text_size(type_px(13.)).line_height(px(19.)).child(time.clone())));
        let rate = format!("{:.2}", fps(seq));
        let rate = rate.trim_end_matches('0').trim_end_matches('.');
        let caption = if path.is_empty() { format!("{size}  ·  {time}") } else { format!("{size}  ·  {rate} fps") };
        (preview, caption, format!("{size} · {time}"))
    }

    fn catalog_card(&self, index: usize, active: bool, width: f32, editor: EntityId, option: &Option<Surface>,
        window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let canvas = self.page == CreationPage::Nodes;
        let (list, current) = if canvas { ("nodeCanvases", &self.board.canvas) } else { ("sequences", &self.video.sequence) };
        let item = &self.data["project"][list][index];
        let target = id(item).to_owned();
        let name = label(&item["name"]);
        let selected = *current == target;
        let p = self.palette;
        let forced = p == NativePalette::Contrast;
        let prefix = if canvas { "canvas" } else { "video" };
        let key = ElementId::from(format!("{prefix}-card-{target}"));
        let (preview, caption, info) = if canvas { self.canvas_cover(&target) } else { self.video_cover(item) };
        let hint = gpui::SharedString::from(format!("{name} · {info}\n{target}"));
        let button = style::selection_card(Button::new(key.clone()).cursor_pointer().focus_visible(|s| s.underline())
            .accessibility_label(hint.clone()).tooltip(move |_, cx| cx.new(|_| StatusHint(hint.clone(), forced)).into()), selected, p)
            .w(px(width)).flex_none().p(px(9.)).text_left();
        let (button, lift) = style::feedback(button, key, self.wire.scope().epoch, true, p, window, cx);
        let title = div().flex().w_full().min_w_0().gap_1().items_center().text_size(type_px(17.)).line_height(px(24.))
            .text_color(style::hover_ink(p, if selected { p.selection_ink() } else { p.colors().text }, lift))
            .when(active, |d| d.underline()).when(selected, |d| d.child("✓"))
            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(name.to_owned()));
        let card = style::Projected(button.relative().children(option.as_ref().map(|layer| layer(15., lift))))
            .child(preview).child(title.pr(px(66.)).when(!canvas, |d| d.mt_2().text_size(type_px(21.)).line_height(px(30.))))
            .child(studio::caption(&caption, p).w_full().truncate().when(!canvas, |d| d.text_size(type_px(16.)).line_height(px(24.))))
            .on_click(cx.listener(move |this, event, window, cx| {
                if primary_activation(event) {
                    this.choose_entry(editor, target.clone(), window, cx);
                    cx.stop_propagation();
                }
            })).with_images().into_any_element();
        let key = id(item).to_owned();
        let (action, hint, edit) = if canvas { ("管理", "管理画布", CanvasEdit::Manage(key.clone())) }
            else { ("删除…", "删除视频项目", CanvasEdit::Remove(key.clone())) };
        let manage = self.project_button(format!("{prefix}-manage-{key}"), action, option, window, cx,
            move |this, window, cx| this.edit_canvas(Some(edit.clone()), window, cx))
            .px_2().h(px(30.)).text_size(type_px(15.)).accessibility_label(format!("{hint} {name}"));
        div().relative().w(px(width)).h_full().flex_none().child(card)
            .child(div().absolute().right(px(8.)).bottom(px(29.)).occlude().child(manage)).into_any_element()
    }
}

#[cfg(test)]
#[test]
fn cards_identify_covers_audio_only_and_unillustrated_edits() {
    let mut seq = json!({"tracks":[new_track("video", 0, 0), new_track("audio", 0, 0)]});
    assert_eq!(poster_source(&seq), Err("空时间线"));
    seq["tracks"][1]["clips"] = json!([{"id":"sound", "assetId":"voice"}]);
    assert_eq!(poster_source(&seq), Err("仅音频"));
    seq["tracks"][0]["generations"] = json!([{"kind":"aiVideo","shots":[]}]);
    assert_eq!(poster_source(&seq), Err("暂无画面"));
    seq["tracks"][0]["generations"][0]["frames"] = json!([{"assetId":"still","submit":false}]);
    assert_eq!(poster_source(&seq), Ok(Some("still")));
    seq["tracks"][0]["hidden"] = json!(true);
    assert_eq!(poster_source(&seq), Err("暂无画面"));
    seq["coverId"] = json!("painting");
    assert_eq!(poster_source(&seq), Ok(Some("painting")));
}

#[cfg(all(test, target_os = "linux"))]
pub(super) fn check_poster_visits(panel: &Entity<CreationPanel>, win: gpui::AnyWindowHandle, cx: &mut App) {
    let requests = Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = requests.clone();
    let _sub = cx.subscribe(panel, move |_, req: &BusinessRequest, _| sink.borrow_mut().push(req.clone()));
    panel.update(cx, |p, _| {
        p.hover.set_scope(p.wire.scope().clone());
        let videos = list(&mut p.data["project"], "sequences");
        let current = videos.pop().unwrap();
        videos.extend((0..100).map(|i| json!({"id":format!("pick-{i}"),"name":format!("镜头 {i}"),
            "fps":30,"fpsDen":1,"width":640,"height":360,"tracks":[],"coverId":"art"})));
        videos.push(current);
    });
    let show = |query: Option<&str>, cx: &mut App| win.update(cx, |_, window, cx| {
        panel.update(cx, |p, cx| {
            if let Some(q) = query { p.fields[SEARCH].update(cx, |s, cx| s.set_value(q.to_owned(), window, cx)); }
            else { p.open_catalog(cx.focus_handle(), window, cx); }
        });
        window.refresh();
        window.draw(cx).clear(cx);
    }).unwrap();
    let take = || {
        let request = requests.borrow_mut().pop().unwrap();
        assert!(requests.borrow().is_empty());
        assert_eq!(request.params["operation"], "preview");
        assert_eq!(request.params["args"]["poster"], true);
        request
    };
    show(None, cx);
    let first = take();
    assert!(panel.read(cx).ready());
    assert!(panel.read(cx).video.catalog.as_ref().unwrap().scroll.offset().y < px(-5000.));
    assert_ne!(first.params["args"]["sequenceId"], "pick-0");
    show(None, cx);
    assert!(requests.borrow().is_empty());
    let finish = |req: BusinessRequest, cx: &mut App| panel.update(cx, |p, cx| p.receive(&Response {
        connection_epoch: 1, ticket: req.ticket, id: req.ticket, method: req.method,
        result: Ok(json!({"payload":{"poster":"poster.png"}}))
    }, cx));
    finish(first, cx);
    assert!(panel.read(cx).video.catalog.as_ref().unwrap().posters.is_empty());
    show(Some("pick-46"), cx);
    let second = take();
    assert_eq!(second.params["args"]["sequenceId"], "pick-46");
    finish(second, cx);
    assert_eq!(panel.read(cx).video.catalog.as_ref().unwrap().posters["pick-46"], "poster.png");
    panel.update(cx, |p, _| p.video.stop());
}
