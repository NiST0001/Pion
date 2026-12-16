//! The project library and its editor share one floating surface above the home galleries.
use super::*;
use gpui::{AnyElement, FocusHandle, Focusable, KeyDownEvent, MouseDownEvent};
use studio::Surface;

#[cfg(all(test, target_os = "linux"))]
mod tests;

const SEARCH: &str = "homeQuery";
const SIDE: f32 = 196.;
const TILE: f32 = 220.;
const GAP: f32 = 12.;

// Size for the unfiltered set so typing never moves the search field or the close button.
fn grid_size(room: f32, count: usize) -> gpui::Size<gpui::Pixels> {
    let columns = (((room + GAP) / (SIDE + GAP)).floor() as usize).clamp(1, count.clamp(1, 4));
    let width = ((TILE + GAP) * columns as f32 - GAP).min(room);
    let side = (width + GAP) / columns as f32 - GAP;
    gpui::size(px(width), px(if count > columns { 2. * side + GAP } else { side }))
}

struct Manager {
    focus: FocusHandle,
    close: FocusHandle,
    previous: Option<FocusHandle>,
    target: Option<FocusHandle>,
    scroll: ScrollHandle,
    filter: (bool, String),
}

impl CreationPanel {
    pub(in crate::creation) fn managing_projects(&self) -> bool {
        self.form["projectsOpen"] == true || self.form["homeProject"].is_string() || self.form["homeAction"].is_string()
    }

    pub(super) fn project_button(&self, key: impl Into<ElementId>, title: &'static str, option: &Option<Surface>,
        window: &mut Window, cx: &mut Context<Self>, action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static)
        -> style::Projected<Button> {
        self.floating_action(key, title, self.ready(), option, window, cx)
            .on_click(cx.listener(move |this, event, window, cx| {
                cx.stop_propagation();
                if !primary_activation(event) || !this.ready() || this.settings_composing(window, cx) { return; }
                action(this, window, cx);
                cx.notify();
            }))
    }

    fn dismiss_projects(&mut self, previous: &Option<FocusHandle>, window: &mut Window, cx: &mut Context<Self>) {
        self.edit_project(None, None);
        self.form["projectsOpen"] = json!(false);
        if let Some(previous) = previous { window.focus(previous, cx); } else { window.blur(cx); }
        cx.notify();
    }

    pub(super) fn back_from_project(&mut self, previous: &Option<FocusHandle>, window: &mut Window, cx: &mut Context<Self>) {
        if self.form["projectsOpen"] == true { self.cancel_project_edit(); }
        else { self.dismiss_projects(previous, window, cx); }
    }

    pub(super) fn project_overlay(&mut self, projects: Rc<BTreeMap<String, ProjectLabel>>, limit: usize,
        window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.managing_projects() { return None; }
        let manager = window.use_keyed_state("creation-project-manager", cx, |window, cx| Manager {
            focus: cx.focus_handle(), close: cx.focus_handle(), previous: window.focused(cx),
            target: None, scroll: ScrollHandle::new(), filter: Default::default(),
        });
        // The local file chooser has its own foreground glass and keyboard scope.
        if Self::choosing_path(cx) {
            manager.update(cx, |m, _| m.target = None);
            return None;
        }
        let p = self.palette;
        let viewport = window.viewport_size();
        let editing = self.form["homeProject"].is_string() || self.form["homeAction"].is_string();
        let grid = grid_size((viewport.width.as_f32() - 64.).max(1.), projects.len());
        let width = if editing { px(616.) } else { (px(32.) + grid.width).max(px(376.)) };
        let (shell, option) = studio::floating("home-manager", p, window, cx);
        let focus = manager.read(cx).focus.clone();
        let previous = manager.read(cx).previous.clone();
        let close = previous.clone();
        let outside = previous.clone();
        let scope = focus.clone();
        let title = if editing { self.project_edit_title() } else { "工程管理" };
        let last = manager.read(cx).close.clone();
        let button = self.project_button("home-close", "×", &option, window, cx,
            move |this, window, cx| this.dismiss_projects(&close, window, cx))
            .w(px(38.)).px_0().text_size(px(22.)).accessibility_label("关闭工程管理");
        let heading = div().w_full().flex().flex_none().items_center().justify_between().child(studio::heading(title))
            .child(style::Projected(button.0.track_focus(&last).tab_index(1)));
        let mut body = shell.w(width.min((viewport.width - px(32.)).max(px(1.))))
            .max_h((viewport.height - px(42.)).max(px(1.))).track_focus(&focus).tab_group().key_context("OneironProjectManager")
            .role(gpui::Role::Dialog).aria_label(title)
            .child(heading)
            .on_mouse_down_out(cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                if this.ready() && !this.settings_composing(window, cx) { this.dismiss_projects(&outside, window, cx); }
                window.prevent_default();
                cx.stop_propagation();
            }))
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                let mods = key.modifiers;
                if mods.control || mods.alt || mods.platform || mods.function || event.prefer_character_input
                    || !(key.key == "tab" || key.key == "escape" && !mods.shift) || this.settings_composing(window, cx) { return; }
                window.prevent_default();
                cx.stop_propagation();
                if key.key == "tab" {
                    if mods.shift { window.focus_prev(cx); } else { window.focus_next(cx); }
                    if !scope.contains_focused(window, cx) {
                        if mods.shift && this.ready() { window.focus(&last, cx); }
                        else {
                            window.focus(&scope, cx);
                            if this.ready() { window.focus_next(cx); }
                        }
                    }
                } else if !event.is_held && this.ready() {
                    if editing { this.back_from_project(&previous, window, cx); }
                    else { this.dismiss_projects(&previous, window, cx); }
                    cx.notify();
                }
            }));
        if let Some(message) = self.error.as_ref().or(self.notice.as_ref()) {
            body = body.child(studio::caption(message, p).w_full().whitespace_normal());
        }
        let target = if editing {
            body = body.child(div().id("home-editor-scroll").w_full().min_h_0().overflow_y_scroll()
                .child(self.project_editor(&option, manager.read(cx).previous.clone(), window, cx)));
            ["homeName", "homeFile", "homeDir"].iter().find_map(|&k| self.fields.get(k).map(|f| f.focus_handle(cx))).unwrap_or(focus)
        } else {
            let search = self.search_input(SEARCH, "搜索全部工程 · 名称、路径或 ID", window, cx);
            body = body.child(self.project_grid(grid, projects, limit, &manager, &search, &option, window, cx));
            search.focus_handle(cx)
        };
        manager.update(cx, |m, cx| {
            if self.enabled && m.target.as_ref() != Some(&target) {
                window.focus(&target, cx);
                m.target = Some(target);
            }
        });
        let stage = div().id("home-project-stage").w(viewport.width).h(viewport.height).occlude()
            .flex().items_center().justify_center().bg(gpui::rgba(0x00000048))
            .on_scroll(|_, window, cx| { window.prevent_default(); cx.stop_propagation(); }).child(body);
        Some(motion::popup(stage, Default::default(), p, window, cx))
    }

    fn project_grid(&self, size: gpui::Size<gpui::Pixels>, projects: Rc<BTreeMap<String, ProjectLabel>>, limit: usize, manager: &Entity<Manager>,
        search: &Entity<InputState>, option: &Option<Surface>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let entries = rows(&self.data["entries"]);
        let query = search.read(cx).value().trim().to_lowercase();
        let ProjectList { indices, all, has_recent } = project_list(entries, self.form["homeAll"] == true, limit, &query);
        let scroll = manager.update(cx, |m, _| {
            if m.filter.0 != all || m.filter.1 != query {
                m.scroll.set_offset(Default::default());
                m.filter = (all, query);
            }
            m.scroll.clone()
        });
        let field = search.clone();
        let mut bar = style::actions().flex_none();
        for (value, title) in [(false, "最近打开"), (true, "全部工程")] {
            if !value && !has_recent { continue; }
            let search = search.clone();
            let button = self.project_button(format!("home-all-{value}"), title, option, window, cx, move |this, window, cx| {
                this.form["homeAll"] = json!(value);
                if !value { search.update(cx, |s, cx| s.set_value("", window, cx)); }
            });
            bar = bar.child(studio::active(button.selected(all == value), all == value, p, window, cx));
        }
        let mut grid = div().id("home-project-grid").w(size.width).h(size.height).min_h_0().self_center()
            .flex().flex_col().overflow_y_scroll().track_scroll(&scroll);
        if indices.is_empty() {
            grid = grid.child(studio::caption("没有匹配的工程。", p).py_4());
        } else {
            // The home reply already sorts media by descending update time.
            let mut covers = BTreeMap::new();
            for (i, item) in rows(&self.data["recent"]).iter().enumerate() {
                let id = label(&item["projectId"]);
                if !label(&item["thumbnail"]).is_empty() && !covers.contains_key(id) { covers.insert(id.to_owned(), i); }
            }
            let owner = cx.weak_entity();
            let option = option.clone();
            grid = grid.child(RowBand::squares(indices.len(), SIDE, GAP, move |visible, grid, window, cx| {
                owner.update(cx, |view, cx| {
                    let entries = rows(&view.data["entries"]);
                    visible.map(|i| {
                        let id = label(&entries[indices[i]]["id"]);
                        let cover = covers.get(id).map_or("", |&i| label(&view.data["recent"][i]["thumbnail"]));
                        view.project_card(id, &projects[id], cover, grid.bounds(i).size.width.as_f32(), &option, window, cx)
                    }).collect()
                }).unwrap_or_default()
            }));
        }
        div().w_full().min_w_0().min_h_0().flex().flex_col().gap_3()
            .child(crate::glass_window::session_dialog::name_field(search, p).flex_none()).child(bar).child(grid)
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "enter" && event.keystroke.modifiers == Default::default() && !event.is_held
                    && !event.prefer_character_input && field.focus_handle(cx).is_focused(window)
                    && this.ready() && !this.settings_composing(window, cx) {
                    let query = field.read(cx).value().trim().to_lowercase();
                    let entries = rows(&this.data["entries"]);
                    if !query.is_empty() && let [i] = project_list(entries, true, 0, &query).indices.as_slice() {
                        let id = label(&entries[*i]["id"]).to_owned();
                        this.open_project(&id, CreationPage::Assets, "", cx);
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
    }

    fn project_card(&self, id: &str, project: &ProjectLabel, cover: &str, side: f32, option: &Option<Surface>,
        window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let current = self.data["project"]["id"] == id;
        let name = div().w_full().pr(px(64.)).truncate().font_weight(FontWeight::SEMIBOLD).text_size(px(18.))
            .when(current, |d| d.text_color(rgb(p.selection_ink())).child("✓ ")).child(project.title.clone());
        let preview = studio::media_well().h(px((side - 80.).max(1.))).flex_none()
            .when(cover.is_empty(), |d| d.text_size(px(38.)).text_color(rgb(p.selection_ink()))
                .child(project.title.chars().take(1).collect::<String>()))
            .when(!cover.is_empty(), |d| d.child(self.thumb(cover, side - 20., side - 80.)));
        let hint = format!("打开工程 {} · {}\n{id}", project.title, project.file);
        let card = self.open_card(id, CreationPage::Assets, "", hint, option.as_ref(), window, cx)
            .child(preview).child(name).child(studio::caption(&project.file, p).w_full().truncate()).with_images();
        let target = id.to_owned();
        let manage = self.project_button(format!("home-manage-{id}"), "管理", option, window, cx, move |this, _, cx| {
            if this.page != CreationPage::Home { this.show(CreationPage::Home, cx); }
            this.form["projectsOpen"] = json!(true);
            this.edit_project(Some(&target), None);
        }).px_2().h(px(30.)).text_size(px(15.)).accessibility_label(format!("管理工程 {}，{}", project.title, project.file));
        div().size_full().relative().child(card).child(div().absolute().right(px(9.)).bottom(px(31.)).occlude().child(manage)).into_any_element()
    }
}
