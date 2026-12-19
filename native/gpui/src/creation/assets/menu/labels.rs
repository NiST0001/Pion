use super::*;
use crate::theme::{LABEL_COLORS, WHITE, label_rgb};
use gpui::Bounds;
use std::{cell::Cell, rc::Rc, time::{Duration, Instant}};

#[derive(Default)]
pub(super) struct TagMenu {
    pub(super) since: Option<Instant>,
    pub(super) open: bool,
    pub(super) manage: Option<String>,
    pub(super) deleting: bool,
    anchor: Rc<Cell<Bounds<Pixels>>>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
}

fn measure(slot: Rc<Cell<Bounds<Pixels>>>) -> impl IntoElement {
    canvas(move |b, _, _| slot.set(b), |_, _, _, _| ()).absolute().inset_0().size_full()
}

impl TagMenu {
    pub(super) fn anchor(&self) -> impl IntoElement + use<> { measure(self.anchor.clone()) }

    pub(super) fn contains(&self, at: Point<Pixels>) -> bool { self.open && self.bounds.get().contains(&at) }

    pub(super) fn hover(&mut self, tags: bool, cx: &mut Context<CreationPanel>) {
        if tags {
            if self.open || self.since.is_some() { return; }
            self.since = Some(cx.background_executor().now());
        } else if self.since.is_some() || self.open {
            self.since = None;
            self.open = false;
            self.manage = None;
        } else { return; }
        cx.notify();
    }

    pub(super) fn tick(&mut self, window: &mut Window, cx: &App) {
        if let Some(start) = self.since {
            if !self.anchor.get().contains(&window.mouse_position()) {
                self.since = None;
            } else if cx.background_executor().now().saturating_duration_since(start) >= Duration::from_millis(200) {
                self.open = true;
                self.since = None;
            } else { window.request_animation_frame(); }
        }
    }
}

impl CreationPanel {
    pub(super) fn tag_color(&self, tag: &str) -> u32 {
        label_rgb(label(&self.data["project"]["tagColors"][tag])).unwrap_or(WHITE)
    }

    pub(super) fn draft_tag_color(&self, cx: &App) -> Option<u32> {
        label_rgb(&self.value(COLOR, cx))
    }

    pub(in crate::creation::assets) fn tag_dot(&self, tag: &str) -> Div {
        let ink = if self.palette == NativePalette::Contrast { WHITE } else { self.tag_color(tag) };
        div().flex_none().size(px(10.)).rounded_full().bg(rgb(ink))
    }

    pub(super) fn tag_palette(&self, input: &Entity<InputState>, layer: &Option<studio::Surface>,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        let selected = self.draft_tag_color(cx);
        let p = self.palette;
        let mut colors = style::actions().gap_1();
        for (name, color) in LABEL_COLORS {
            let field = input.clone();
            let active = selected == Some(color);
            let icon = if p == NativePalette::Contrast { name } else { "" };
            let button = self.floating_action(format!("asset-color-{color}"), icon, true, layer, window, cx)
                .accessibility_label(format!("{name}色 #{color:06X}")).selected(active)
                .size(px(36.)).px_0().relative().items_center().justify_center()
                .when(p != NativePalette::Contrast, |b| b.child(div().absolute().size(px(22.)).rounded_full()
                    .bg(rgb(color)).flex().items_center().justify_center()
                    .when(active, |d| d.text_color(rgb(0)).child("✓"))))
                .on_click(cx.listener(move |_, event, window, cx| {
                    if !primary_activation(event) { return; }
                    field.update(cx, |s, cx| { s.set_value(format!("#{color:06X}"), window, cx); s.focus(window, cx); });
                    cx.stop_propagation();
                    cx.notify();
                }));
            colors = colors.child(button);
        }
        let hex = div().flex().items_center().gap_2().child("HEX")
            .child(style::input_with(input, p, None).flex_1().min_w_0())
            .when_some(selected, |d, color| d.child(div().size(px(22.)).rounded_full().bg(rgb(color))));
        div().flex().flex_col().gap_2().child(colors).child(hex)
            .when(selected.is_none(), |d| d.child(studio::caption("请输入六位色值，例如 #7DB8FF", p)))
    }

    pub(in crate::creation::assets) fn library_tags(&self) -> BTreeSet<&str> {
        let project = &self.data["project"];
        rows(&project["libraryTags"]).iter().map(label).chain(rows(&project["assets"]).iter().flat_map(tags)).collect()
    }

    pub(super) fn change_tag(&mut self, action: &str, tag: &str, next: Option<&str>, cx: &mut Context<Self>) {
        let mut args = json!({"tagAction":action, "tag":tag});
        if let Some(name) = next { args["newTag"] = json!(name); }
        if self.fields.contains_key(COLOR) && let Some(rgb) = self.draft_tag_color(cx) {
            args["tagColor"] = json!(format!("#{rgb:06X}"));
        }
        if matches!(action, "add" | "remove") { args["ids"] = json!(self.selected_assets()); }
        self.send("assets.update", args, cx);
    }

    fn tag_counts(&self) -> BTreeMap<&str, usize> {
        let mut counts: BTreeMap<_, _> = self.library_tags().into_iter().map(|tag| (tag, 0)).collect();
        for asset in rows(&self.data["project"]["assets"]) {
            if self.form["assetIds"][studio::id(asset)] == true {
                for tag in tags(asset) { *counts.entry(tag).or_default() += 1; }
            }
        }
        counts
    }

    pub(in crate::creation::assets) fn tag_editor(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let count = self.selected_assets().len();
        let mut line = style::actions().child(studio::heading("标签"));
        for (tag, used) in self.tag_counts() {
            let name = tag.to_owned();
            let title = marked(tag, used, count);
            let button = self.action(format!("organize-tag-{tag}"), &title, window, cx, move |this, cx| {
                this.change_tag(if used == count { "remove" } else { "add" }, &name, None, cx);
            });
            line = line.child(studio::active(button, used == count, self.palette, window, cx).gap_2().child(self.tag_dot(tag)));
        }
        let button = self.menu_item("organize-tag-new".into(), "＋ 新建标签".into(), window, cx).w(px(144.));
        line.child(button.on_click(cx.listener(|this, event, window, cx| {
            if !primary_activation(event) || !this.ready() { return; }
            let trigger = window.focused(cx).unwrap_or_else(|| cx.focus_handle());
            let menu = Menu { folder: None, target: this.selected_assets().into_iter().next(), anchor: window.mouse_position(),
                focus: cx.focus_handle(), trigger, editing: None, deleting: None, tags: TagMenu::default() };
            this.quick_edit(menu, Edit::NewTag, window, cx);
            cx.notify();
        })))
    }

    pub(super) fn tag_popup(&self, menu: &Menu, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let viewport = window.viewport_size();
        let width = (viewport.width - px(16.)).clamp(px(1.), px(240.));
        let row = menu.tags.anchor.get();
        let x = if row.right() + px(8.) + width <= viewport.width || row.left() < width + px(8.) {
            row.right() + px(8.)
        } else { row.left() - width - px(8.) };
        let body = style::context_menu("asset-tags", &menu.focus, self.palette, window, cx)
            .w(width).text_color(rgb(self.palette.colors().text)).child(measure(menu.tags.bounds.clone()));
        let mut list = div().id("asset-tags-list").w_full().flex().flex_col().gap_1().smooth_y(window, cx, None)
            .max_h((viewport.height - px(40.)).max(px(36.)));
        let counts = self.tag_counts();
        let total = self.selected_assets().len();
        if let Some(tag) = &menu.tags.manage {
            let name = tag.clone();
            list = list.child(self.menu_item("tag-back".into(), format!("‹  {tag}"), window, cx)
                .child(self.tag_dot(tag))
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(menu) = &mut this.asset_menu { menu.tags.manage = None; cx.notify(); }
                })))
                .child(self.menu_item("tag-rename".into(), "修改标签…".into(), window, cx)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.asset_command(Command::Edit(Edit::RenameTag), window, cx);
                        cx.notify();
                    })))
                .child(self.menu_item("tag-delete".into(), "从整个工程删除标签".into(), window, cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(menu) = &mut this.asset_menu { menu.tags.deleting = true; }
                        this.change_tag("delete", &name, None, cx);
                    })));
        } else {
            list = list.child(self.menu_item("tag-new".into(), "＋ 新建标签…".into(), window, cx)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.asset_command(Command::Edit(Edit::NewTag), window, cx);
                    cx.notify();
                })));
            for (tag, used) in counts {
                let name = tag.to_owned();
                let manage = name.clone();
                list = list.child(self.menu_item(format!("tag-entry-{tag}"), marked(tag, used, total), window, cx)
                    .child(self.tag_dot(tag))
                    .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, _, window, cx| {
                        if let Some(menu) = &mut this.asset_menu { menu.tags.manage = Some(manage.clone()); }
                        window.prevent_default();
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, event, _, cx| {
                        if primary_activation(event) {
                            this.change_tag(if used == total { "remove" } else { "add" }, &name, None, cx);
                        }
                    })));
            }
        }
        motion::popup(body.child(list), point(x, row.top() - px(8.)), self.palette, window, cx)
    }
}

fn marked(tag: &str, used: usize, total: usize) -> String {
    if used == 0 { tag.to_owned() } else if used == total { format!("✓  {tag}") } else { format!("−  {tag}  ·  {used}/{total}") }
}
