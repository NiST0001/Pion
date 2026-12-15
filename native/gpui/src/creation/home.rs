use super::*;
use crate::controls::{StatusHint, primary_activation};
use gpui::FontWeight;
use gpui_base::input::InputEvent;
use pion_native_dev::row_band::{RowBand, RowGrid};
use std::cmp::Reverse;

mod editor;
use editor::START;

// The window registers its existing picker here for both project and asset forms.
pub(super) struct CreationPicker(pub(super) crate::system::file_picker::Picker);
impl gpui::Global for CreationPicker {}

const GALLERIES: &[(&str, &str, CreationPage)] = &[
    ("video", "最近影片", CreationPage::Video),
    ("image", "图片画廊", CreationPage::Images),
    ("entity", "最近实体", CreationPage::Entities),
];

struct ProjectList {
    indices: Vec<usize>,
    all: bool,
    has_recent: bool,
}

fn project_list(entries: &[Value], all: bool, limit: usize, query: &str) -> ProjectList {
    let opened = |i: usize| entries[i]["openedAt"].as_u64().unwrap_or_default();
    let has_recent = limit > 0 && (0..entries.len()).any(|i| opened(i) > 0);
    let all = all || !has_recent || !query.is_empty();
    let mut indices: Vec<_> = (0..entries.len()).filter(|&i| {
        if !all { return opened(i) > 0; }
        query.is_empty() || ["name", "file", "id"].iter().any(|&k| label(&entries[i][k]).to_lowercase().contains(query))
    }).collect();
    if all {
        indices.sort_by_cached_key(|&i| (label(&entries[i]["name"]).to_lowercase(), label(&entries[i]["file"])));
    } else {
        // The registry places the most recent open first, including same-millisecond ties.
        indices.sort_by_key(|&i| Reverse(opened(i)));
        indices.truncate(limit);
    }
    ProjectList { indices, all, has_recent }
}

struct ProjectLabel { title: String, file: String }

// Number only homonyms, in path order, so opening a project never changes its caption.
fn project_labels(entries: &[Value]) -> BTreeMap<String, ProjectLabel> {
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for e in entries { groups.entry(label(&e["name"])).or_default().push(e); }
    let mut labels = BTreeMap::new();
    for (name, mut group) in groups {
        group.sort_by_key(|e| label(&e["file"]));
        for (i, e) in group.iter().enumerate() {
            let title = if group.len() > 1 { format!("{} · {name}", i + 1) } else { name.to_owned() };
            labels.insert(label(&e["id"]).to_owned(), ProjectLabel { title, file: label(&e["file"]).to_owned() });
        }
    }
    labels
}

fn gallery_indices(recent: &[Value], kind: &str) -> Vec<usize> {
    let mut items: Vec<_> = (0..recent.len()).filter(|&i| recent[i]["kind"] == kind).collect();
    items.sort_by_key(|&i| (Reverse(recent[i]["updatedAt"].as_u64()), label(&recent[i]["projectId"]), label(&recent[i]["id"])));
    items
}

fn film_position(recent: &[Value], films: &[usize], selected: &Value) -> usize {
    films.iter().position(|&i| recent[i]["projectId"] == selected[0] && recent[i]["id"] == selected[1]).unwrap_or(0)
}

impl CreationPanel {
    pub(super) fn home_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let mut page = div().w_full().min_w_0().flex().flex_col().gap_4();
        let Some(entries) = self.data["entries"].as_array() else { return page; };
        if self.form["homeAction"].is_string() || self.form["homeProject"].is_string() {
            return page.child(self.project_editor(window, cx));
        }
        let empty = entries.is_empty();
        let expanded = self.form["projectsOpen"].as_bool().unwrap_or(rows(&self.data["recent"]).is_empty());
        let mut actions = style::actions();
        if !empty {
            actions = actions.child(self.action("home-projects", "打开工程", window, cx, move |this, _| {
                this.form["projectsOpen"] = json!(!expanded);
            }).selected(expanded).when(expanded, |b| b.underline()));
        }
        for &(op, title) in START {
            actions = actions.child(self.action(format!("home-{op}"), title, window, cx, move |this, _| {
                this.edit_project(None, Some(op));
            }).when(op == "create", |b| b.text_color(rgb(p.selection_ink()))));
        }
        if empty {
            return page.child(style::settings_surface(p, cx).items_center().py(px(52.)).gap_4()
                .child(div().text_size(px(16.)).text_color(rgb(p.selection_ink())).child("Oneiron  /  创作"))
                .child(div().text_size(px(30.)).font_weight(FontWeight::SEMIBOLD).child("从第一个工程开始"))
                .child(style::settings_hint("把角色、画面和分镜保存在同一个本机工程里。", p))
                .child(actions.justify_center()));
        }
        let projects = Rc::new(project_labels(entries));
        page = page.child(style::settings_header("我的工程", "", p).child(actions));
        if expanded { page = page.child(self.project_picker(projects.clone(), window, cx)); }
        for &(kind, title, target) in GALLERIES {
            let items = gallery_indices(rows(&self.data["recent"]), kind);
            if !items.is_empty() { page = page.child(self.home_gallery(title, target, items, projects.clone(), window, cx)); }
        }
        page
    }

    fn project_picker(&mut self, projects: Rc<BTreeMap<String, ProjectLabel>>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let search = self.fields.entry("homeQuery".into()).or_insert_with(|| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("搜索全部工程 · 名称、路径或 ID"));
            cx.subscribe_in(&input, window, |this, input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) { cx.notify(); }
                if matches!(event, InputEvent::PressEnter { shift: false, secondary: false }) && this.ready()
                    && !this.settings_composing(window, cx) {
                    let query = input.read(cx).value().trim().to_lowercase();
                    let entries = rows(&this.data["entries"]);
                    if !query.is_empty() && let [i] = project_list(entries, true, 0, &query).indices.as_slice() {
                        let id = label(&entries[*i]["id"]).to_owned();
                        this.open_project(&id, CreationPage::Assets, "", cx);
                    }
                }
            }).detach();
            input
        }).clone();
        let query = search.read(cx).value().trim().to_lowercase();
        let entries = rows(&self.data["entries"]);
        let limit = self.settings["recentLimit"].as_u64().map_or(entries.len(), |n| n as usize);
        let ProjectList { indices, all, has_recent } = project_list(entries, self.form["homeAll"] == true, limit, &query);
        let mut bar = style::actions().child(div().min_w_0().w(px(280.)).flex_grow(1.).child(style::input(&search, p, cx)));
        for (value, title) in [(false, "最近打开"), (true, "全部工程")] {
            if !value && !has_recent { continue; }
            bar = bar.child(self.action(format!("home-all-{value}"), title, window, cx, move |this, _| {
                this.form["homeAll"] = json!(value);
                if !value { this.fields.remove("homeQuery"); }
            }).selected(all == value).when(all == value, |b| b.underline().text_color(rgb(p.selection_ink()))));
        }
        let body = div().w_full().flex().flex_col().gap_2().child(bar);
        if indices.is_empty() { return body.child(style::settings_hint("没有匹配的工程。", p)); }
        let owner = cx.weak_entity();
        body.child(RowBand::new(indices.len(), 76., 8., move |visible, _, window, cx| {
            owner.update(cx, |view, cx| {
                let entries = rows(&view.data["entries"]);
                indices[visible].iter().map(|&i| {
                    let entry = &entries[i];
                    let id = label(&entry["id"]).to_owned();
                    let ProjectLabel { title: name, file } = &projects[&id];
                    let current = view.data["project"]["id"] == id;
                    let card = view.open_card(&id, CreationPage::Assets, "", format!("打开工程 {name} · {file}\n{id}"), window, cx)
                        .child(div().w_full().truncate().text_size(px(19.)).font_weight(FontWeight::SEMIBOLD)
                            .when(current, |d| d.text_color(rgb(p.selection_ink())).child("✓ ")).child(name.to_owned()))
                        .child(div().w_full().truncate().text_size(px(15.)).text_color(rgb(p.colors().muted)).child(file.to_owned()));
                    let manage = view.action(format!("home-manage-{id}"), "管理", window, cx, move |this, cx| {
                        // Before the first open, other destinations can also host the home picker.
                        if this.page != CreationPage::Home { this.show(CreationPage::Home, cx); }
                        this.edit_project(Some(&id), None);
                    }).accessibility_label(format!("管理工程 {name}，{file}"));
                    div().size_full().flex().items_center().gap_2()
                        .child(div().h_full().min_w_0().flex_1().child(card)).child(manage).into_any_element()
                }).collect()
            }).unwrap_or_default()
        }))
    }

    fn open_card(&self, project: &str, page: CreationPage, object: &str, title: String,
        window: &mut Window, cx: &mut Context<Self>) -> style::Projected<Button> {
        let key = ElementId::from(format!("home-open-{page:?}-{project}-{object}"));
        let (project, object) = (project.to_owned(), object.to_owned());
        let enabled = self.ready();
        let selected = page == CreationPage::Assets && self.data["project"]["id"] == project;
        let hint = gpui::SharedString::from(title);
        let forced = self.palette == NativePalette::Contrast;
        let button = style::selection_card(Button::new(key.clone()).disabled(!enabled)
            .accessibility_label(hint.clone()).tooltip(move |_, cx| cx.new(|_| StatusHint(hint.clone(), forced)).into())
            .when(enabled, |b| b.cursor_pointer()).focus_visible(|s| s.underline()), selected, self.palette)
            .p(px(10.)).text_left().text_color(rgb(self.palette.colors().text));
        style::selection_feedback(button, key, self.wire.scope().epoch, enabled, 15., self.palette, window, cx)
            .on_click(cx.listener(move |this, event, _, cx| {
                if this.ready() && primary_activation(event) { this.open_project(&project, page, &object, cx); cx.stop_propagation(); }
            }))
    }

    fn home_gallery(&self, title: &str, page: CreationPage, mut indices: Vec<usize>, projects: Rc<BTreeMap<String, ProjectLabel>>,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let film = page == CreationPage::Video;
        let mut header = style::settings_row(title, "", p);
        if film && indices.len() > 1 {
            let count = indices.len();
            let recent = rows(&self.data["recent"]);
            let index = film_position(recent, &indices, &self.form["film"]);
            let key = |pos: usize| {
                let item = &recent[indices[pos % count]];
                json!([item["projectId"], item["id"]])
            };
            let (prev, next) = (key(index + count - 1), key(index + 1));
            header = header.child(style::actions()
                .child(self.action("home-film-prev", "‹", window, cx, move |this, _| {
                    this.form["film"] = prev.clone();
                }).accessibility_label("上一部影片"))
                .child(format!("{} / {count}", index + 1))
                .child(self.action("home-film-next", "›", window, cx, move |this, _| {
                    this.form["film"] = next.clone();
                }).accessibility_label("下一部影片")));
            indices = vec![indices[index]];
        }
        let count = indices.len();
        let owner = cx.weak_entity();
        let build = move |visible: std::ops::Range<usize>, grid: RowGrid, window: &mut Window, cx: &mut App| {
            owner.update(cx, |view, cx| {
                visible.map(|i| {
                    let item = &rows(&view.data["recent"])[indices[i]];
                    let name = label(&item["name"]);
                    let project_id = label(&item["projectId"]);
                    let object_id = label(&item["id"]);
                    let (project, file) = projects.get(project_id).map_or((label(&item["projectName"]), ""),
                        |e| (e.title.as_str(), e.file.as_str()));
                    let card = view.open_card(project_id, page, object_id,
                        format!("{name} · {project}\n{file}\n{object_id}"), window, cx);
                    let size = grid.bounds(i).size;
                    let width = (size.width.as_f32() - 20.).max(1.);
                    let h = (size.height.as_f32() - if film { 20. } else { 76. }).max(1.);
                    let entity = page == CreationPage::Entities;
                    let w = if film { width * 0.56 } else if entity { h } else { width };
                    let path = label(&item["thumbnail"]);
                    let cover = if film { view.hover_thumb(item, grid.bounds(i), w, h, window, cx) }
                    else if path.is_empty() {
                        div().w(px(w)).h(px(h)).flex().items_center().justify_center()
                            .text_size(px(36.)).text_color(rgb(p.selection_ink()))
                            .child(if film { "▶".to_owned() } else { name.chars().take(1).collect() })
                    } else { view.thumb(path, w, h) };
                    let caption = div().min_w_0().flex().flex_col().gap_1()
                        .when(film, |d| d.flex_1().child(div().text_size(px(15.)).text_color(rgb(p.selection_ink())).child("继续剪辑  ›")))
                        .when(!film, |d| d.w_full())
                        .child(div().w_full().truncate().font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(if film { 26. } else { 18. })).child(name.to_owned()))
                        .child(div().w_full().truncate().text_size(px(15.)).text_color(rgb(p.colors().muted)).child(project.to_owned()));
                    card.when(film, |b| b.flex_row().items_center().gap_3())
                        .when(entity, |b| b.items_center().text_center())
                        .child(cover).child(caption).with_images().into_any_element()
                }).collect()
            }).unwrap_or_default()
        };
        div().w_full().flex().flex_col().gap_2().child(header).child(if film {
            RowBand::new(count, 200., 0., build)
        } else { RowBand::squares(count, 184., 12., build) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_uses_open_time_while_searching_all_finds_older_and_forgotten_projects() {
        let entries = json!([
            {"name":"乙", "openedAt":4}, {"name":"甲", "openedAt":9},
            {"name":"A", "file":"/Home/Films/A.oneironproj", "openedAt":0}
        ]);
        let entries = rows(&entries);
        assert_eq!(project_list(entries, false, 1, "").indices, vec![1]);
        assert_eq!(project_list(entries, false, 4, "").indices, vec![1, 0]);
        assert_eq!(project_list(entries, false, 1, "films").indices, vec![2]);
        assert_eq!(project_list(entries, true, 1, "乙").indices, vec![0]);
        assert_eq!(project_list(entries, false, 0, "").indices.len(), 3);
        assert_eq!(project_list(&entries[2..], false, 4, "").indices, vec![0]);
    }

    #[test]
    fn equal_names_stay_distinct_in_the_picker_and_gallery_after_reopening() {
        let mut entries = vec![json!({"id":"b", "name":"片", "file":"/z/project.oneironproj"}),
            json!({"id":"a", "name":"片", "file":"/a/project.oneironproj"})];
        let labels = project_labels(&entries);
        assert_ne!(labels["a"].title, labels["b"].title);
        assert_eq!(project_list(&entries, true, 1, "片").indices, vec![1, 0]);
        entries.reverse();
        assert_eq!(labels["a"].title, project_labels(&entries)["a"].title);
    }

    #[test]
    fn carousel_tracks_the_selected_sequence_in_its_project_across_refresh() {
        let mut recent = vec![json!({"kind":"video","id":"same","projectId":"a","updatedAt":4}),
            json!({"kind":"image","id":"still","projectId":"b","updatedAt":10}),
            json!({"kind":"video","id":"same","projectId":"b","updatedAt":9})];
        let selected = json!(["a", "same"]);
        let films = gallery_indices(&recent, "video");
        assert_eq!(films, vec![2, 0]);
        assert_eq!(film_position(&recent, &films, &selected), 1);
        recent[0]["updatedAt"] = json!(11);
        assert_eq!(film_position(&recent, &gallery_indices(&recent, "video"), &selected), 0);
    }
}
