use pion_native_dev::scroll::SmoothViewport;
use super::*;
use crate::controls::{StatusHint, primary_activation};
use gpui::FontWeight;
use pion_native_dev::row_band::{RowBand, RowGrid};
use std::cmp::Reverse;

mod editor;
mod manager;
use editor::START;

const FILM_RATIO: f32 = 21. / 9.;
const FILM_WIDTH: f32 = 1120.;
const PROJECT_WIDTH: f32 = FILM_WIDTH / 2.;
const COLUMN_GAP: f32 = 24.;
pub(super) const HOME_WIDTH: f32 = FILM_WIDTH + COLUMN_GAP + PROJECT_WIDTH;
const PROJECT_ROW: f32 = 70.;
const ROW_GAP: f32 = 12.;
const HEADER_HEIGHT: f32 = 50.;

const GALLERIES: &[(&str, &str, CreationPage)] = &[
    ("image", "图片画廊", CreationPage::Images),
    ("entity", "最近实体", CreationPage::Entities),
];

struct ProjectList {
    indices: Vec<usize>,
    all: bool,
    has_recent: bool,
}

fn opened_at(entry: &Value) -> u64 { entry["openedAt"].as_u64().unwrap_or_default() }

// Match the picker's stable order, including ties. A zero timestamp means "从最近移除".
pub(super) fn recent_project(entries: &[Value]) -> Option<&str> {
    let entry = entries.iter().min_by_key(|entry| Reverse(opened_at(entry)))?;
    entry["id"].as_str().filter(|_| opened_at(entry) > 0)
}

fn project_list(entries: &[Value], all: bool, limit: usize, query: &str) -> ProjectList {
    let opened = |i: usize| opened_at(&entries[i]);
    let has_recent = limit > 0 && (0..entries.len()).any(|i| opened(i) > 0);
    let all = all || !has_recent || !query.is_empty();
    let mut indices: Vec<_> = (0..entries.len()).filter(|&i| {
        if !all { return opened(i) > 0; }
        query.is_empty() || ["name", "file", "id"].iter().any(|&k| label(&entries[i][k]).to_lowercase().contains(query))
    }).collect();
    if all {
        indices.sort_by_cached_key(|&i| (label(&entries[i]["name"]).to_lowercase(), label(&entries[i]["file"])));
    } else {
        indices.sort_by_key(|&i| Reverse(opened(i)));
        indices.truncate(limit);
    }
    ProjectList { indices, all, has_recent }
}

struct ProjectLabel { title: String, file: String, cover: String }

// Number only homonyms, in path order, so opening a project never changes its caption.
fn project_labels(entries: &[Value], recent: &[Value]) -> BTreeMap<String, ProjectLabel> {
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for e in entries { groups.entry(label(&e["name"])).or_default().push(e); }
    let mut labels = BTreeMap::new();
    for (name, mut group) in groups {
        group.sort_by_key(|e| label(&e["file"]));
        for (i, e) in group.iter().enumerate() {
            let title = if group.len() > 1 { format!("{} · {name}", i + 1) } else { name.to_owned() };
            labels.insert(label(&e["id"]).to_owned(), ProjectLabel {
                title, file: label(&e["file"]).to_owned(), cover: String::new(),
            });
        }
    }
    // Home already supplies newest-first media. Both project views use the same first available thumbnail.
    for item in recent {
        let path = label(&item["thumbnail"]);
        if !path.is_empty() && let Some(project) = labels.get_mut(label(&item["projectId"])) && project.cover.is_empty() {
            project.cover = path.to_owned();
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
        let empty = entries.is_empty();
        let mut actions = style::actions();
        if !empty {
            actions = actions.child(self.action("home-projects", "打开工程", window, cx, |this, _| {
                this.form["projectsOpen"] = json!(true);
            }));
        }
        for &(op, title) in START {
            actions = actions.child(self.action(format!("home-{op}"), title, window, cx, move |this, _| {
                this.edit_project(None, Some(op));
            }).when(op == "create", |b| b.text_color(rgb(p.selection_ink()))));
        }
        let projects = Rc::new(project_labels(entries, rows(&self.data["recent"])));
        let limit = self.settings["recentLimit"].as_u64().map_or(entries.len(), |n| n as usize);
        if empty {
            page = page.child(style::settings_surface(p, cx).items_center().py(px(52.)).gap_4()
                .child(div().text_size(type_px(16.)).text_color(rgb(p.selection_ink())).child("Oneiron  /  创作"))
                .child(div().text_size(type_px(30.)).font_weight(FontWeight::SEMIBOLD).child("从第一个工程开始"))
                .child(creation_hint("把角色、画面和分镜保存在同一个本机工程里。", p))
                .child(actions.justify_center()));
            return page.children(self.project_overlay(projects, limit, window, cx));
        }
        page = page.child(style::settings_header("我的工程", "", p).child(actions));
        let films = gallery_indices(rows(&self.data["recent"]), "video");
        let recent = project_list(entries, false, limit, "");
        if !films.is_empty() || recent.has_recent {
            // Matching flex bases and growth keep the preview twice as wide as the list up to the cap.
            let mut shelf = div().w_full().min_w_0().flex().flex_wrap().items_start().gap(px(COLUMN_GAP));
            if !films.is_empty() {
                shelf = shelf.child(self.home_gallery("最近视频", CreationPage::Video, films, projects.clone(), window, cx)
                    .w(px(FILM_WIDTH / 2.)).max_w(px(FILM_WIDTH)).min_w_0().flex_grow(2.));
            }
            if recent.has_recent {
                shelf = shelf.child(div().w(px(PROJECT_WIDTH / 2.)).max_w(px(PROJECT_WIDTH)).min_w_0().flex_grow(1.).flex().flex_col().gap_2()
                    .child(style::settings_row("最近项目", "", p).min_h(px(HEADER_HEIGHT)))
                    .child(self.recent_rows(recent.indices, projects.clone(), window, cx)));
            }
            page = page.child(shelf);
        }
        for &(kind, title, target) in GALLERIES {
            let items = gallery_indices(rows(&self.data["recent"]), kind);
            if !items.is_empty() { page = page.child(self.home_gallery(title, target, items, projects.clone(), window, cx)); }
        }
        page.children(self.project_overlay(projects, limit, window, cx))
    }

    fn recent_rows(&self, indices: Vec<usize>, projects: Rc<BTreeMap<String, ProjectLabel>>,
        window: &mut Window, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let p = self.palette;
        let owner = cx.weak_entity();
        let height = indices.len() as f32 * (PROJECT_ROW + ROW_GAP) - ROW_GAP;
        let band = RowBand::new(indices.len(), PROJECT_ROW, ROW_GAP, move |visible, _, window, cx| {
            owner.update(cx, |view, cx| {
                let entries = rows(&view.data["entries"]);
                indices[visible].iter().map(|&i| {
                    let id = label(&entries[i]["id"]);
                    let ProjectLabel { title, file, cover } = &projects[id];
                    let current = view.data["project"]["id"] == id;
                    let cover = if cover.is_empty() {
                        div().w(px(72.)).h(px(46.)).flex_none().flex().items_center().justify_center()
                            .child(crate::sidebar::entry_icon(true))
                    } else { view.thumb(cover, 72., 46.) };
                    let info = div().min_w_0().flex_1().flex().flex_col().gap_1()
                        .child(div().w_full().truncate().text_size(type_px(19.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD)
                            .when(current, |d| d.text_color(rgb(p.selection_ink())))
                            .child(if current { format!("✓  {title}") } else { title.clone() }))
                        .child(studio::caption(file, p).w_full().truncate());
                    view.open_card(id, CreationPage::Assets, "", format!("打开工程 {title} · {file}\n{id}"), None, window, cx)
                        .flex_row().items_center().gap_3().px_3()
                        .child(cover).child(info)
                        .child(div().flex_none().text_size(px(20.)).text_color(rgb(p.colors().muted)).child("›"))
                        .with_images().into_any_element()
                }).collect()
            }).unwrap_or_default()
        });
        // Set both limits: otherwise the aspect ratio also narrows a short list to its content height.
        div().id("home-recent").w_full().min_w_0().aspect_ratio(FILM_RATIO / 2.)
            .max_w_full().max_h(px(height)).smooth_y(window, cx, None).child(band)
    }

    fn open_card(&self, project: &str, page: CreationPage, object: &str, title: String,
        layer: Option<&studio::Surface>, window: &mut Window, cx: &mut Context<Self>) -> style::Projected<Button> {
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
        let epoch = self.wire.scope().epoch;
        let card = if let Some(layer) = layer {
            let (button, lift) = style::feedback(button, key, epoch, enabled, self.palette, window, cx);
            style::Projected(button.relative().child(layer(15., lift)))
        } else { style::selection_feedback(button, key, epoch, enabled, 15., self.palette, window, cx) };
        card.on_click(cx.listener(move |this, event, window, cx| {
            if this.ready() && primary_activation(event) && !this.settings_composing(window, cx) {
                this.open_project(&project, page, &object, cx);
                cx.stop_propagation();
            }
        }))
    }

    fn film_card(&self, card: style::Projected<Button>, item: &Value, project: &str, slot: gpui::Bounds<gpui::Pixels>,
        window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = self.palette;
        let width = (slot.size.width.as_f32() - 20.).max(1.);
        let h = (slot.size.height.as_f32() - 20.).max(1.);
        let compact = width < 540.;
        let gap = if compact { 12. } else { 24. };
        // Reserve room for the title on small cards, keeping at least half the card for the frame.
        let w = (width - 120. - gap).clamp(width * 0.55, width * 0.75);
        let path = label(&item["thumbnail"]);
        let frame = if self.managing_projects() { None } else { self.hover_frame(item, slot, w, h, window, cx) };
        let preview = studio::media_well().flex_none().w(px(w)).h(px(h));
        let preview = if let Some(frame) = frame {
            preview.child(frame)
        } else if !path.is_empty() {
            preview.child(self.thumb(path, w, h))
        } else {
            preview.when(p != NativePalette::Contrast, |d| d.bg(gpui::linear_gradient(150.,
                gpui::linear_color_stop(gpui::rgba(0x16191fee), 0.), gpui::linear_color_stop(gpui::rgba(0x31221ad6), 1.))))
                .child(studio::pixel_mark(true, p, (h / 55.).clamp(3., 8.).round() as i32))
        };
        let small = type_px(if compact { 15. } else { 18. });
        let caption = div().min_w_0().flex_1().flex().flex_col().gap_2()
            .child(div().w_full().truncate().font_weight(FontWeight::SEMIBOLD)
                .text_size(type_px((width / 24.).clamp(22., 36.))).child(label(&item["name"]).to_owned()))
            .child(studio::caption(project, p).w_full().truncate().text_size(small))
            .child(div().w_full().truncate().mt(px(if compact { 4. } else { 16. }))
                .text_size(small).text_color(rgb(p.selection_ink())).child("继续剪辑  ›"));
        card.flex_row().items_center().gap(px(gap)).child(preview).child(caption).with_images().into_any_element()
    }

    fn home_gallery(&self, title: &str, page: CreationPage, mut indices: Vec<usize>, projects: Rc<BTreeMap<String, ProjectLabel>>,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let film = page == CreationPage::Video;
        let mut header = style::settings_row(title, "", p).when(film, |d| d.min_h(px(HEADER_HEIGHT)));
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
                }).accessibility_label("上一个视频"))
                .child(format!("{} / {count}", index + 1))
                .child(self.action("home-film-next", "›", window, cx, move |this, _| {
                    this.form["film"] = next.clone();
                }).accessibility_label("下一个视频")));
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
                        format!("{name} · {project}\n{file}\n{object_id}"), None, window, cx);
                    let slot = grid.bounds(i);
                    if film { return view.film_card(card, item, project, slot, window, cx); }
                    let h = (slot.size.height.as_f32() - 76.).max(1.);
                    let entity = page == CreationPage::Entities;
                    let w = if entity { h } else { (slot.size.width.as_f32() - 20.).max(1.) };
                    let path = label(&item["thumbnail"]);
                    let cover = if path.is_empty() {
                        div().w(px(w)).h(px(h)).flex().items_center().justify_center()
                            .text_size(px(36.)).text_color(rgb(p.selection_ink())).child(name.chars().take(1).collect::<String>())
                    } else { view.thumb(path, w, h) };
                    let caption = div().min_w_0().w_full().flex().flex_col().gap_1()
                        .child(div().w_full().truncate().font_weight(FontWeight::SEMIBOLD).text_size(type_px(18.)).child(name.to_owned()))
                        .child(div().w_full().truncate().text_size(type_px(15.)).text_color(rgb(p.colors().muted)).child(project.to_owned()));
                    card.when(entity, |b| b.items_center().text_center())
                        .child(cover).child(caption).with_images().into_any_element()
                }).collect()
            }).unwrap_or_default()
        };
        let gallery = div().w_full().flex().flex_col().gap_2();
        if film { return gallery.child(header).child(RowBand::aspect(FILM_RATIO, build)); }
        let images = page == CreationPage::Images;
        self.section(if images { "home-images" } else { "home-entities" }, &format!("{title} · {count}"),
            images, gallery.child(RowBand::squares(count, 184., 12., build)), window, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_uses_open_time_while_searching_all_finds_older_and_forgotten_projects() {
        let entries = json!([
            {"id":"b","name":"乙", "openedAt":4}, {"id":"a","name":"甲", "openedAt":9},
            {"id":"hidden","name":"A", "file":"/Home/Films/A.oneironproj", "openedAt":0}
        ]);
        let entries = rows(&entries);
        assert_eq!(recent_project(entries), Some("a"));
        assert_eq!(recent_project(&entries[2..]), None);
        assert_eq!(recent_project(&[]), None);
        assert_eq!(project_list(entries, false, 1, "").indices, vec![1]);
        assert_eq!(project_list(entries, false, 4, "").indices, vec![1, 0]);
        assert_eq!(project_list(entries, false, 1, "films").indices, vec![2]);
        assert_eq!(project_list(entries, true, 1, "乙").indices, vec![0]);
        assert_eq!(project_list(entries, false, 0, "").indices.len(), 3);
        assert_eq!(project_list(&entries[2..], false, 4, "").indices, vec![0]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn project_tabs_share_the_first_open_and_keep_the_last_destination() {
        use CreationPage::*;
        gpui_platform::headless().run(|cx| {
            let panel = cx.new(|_| {
                let mut p = CreationPanel::new(Default::default());
                p.wire.set_scope(BusinessScope { target: None, epoch: 1, selection: 1, active: true });
                p.enabled = true;
                p.settings = json!({"installed":true,"enabled":true,"recentLimit":0});
                p
            });
            let requests = Rc::new(std::cell::RefCell::new(Vec::new()));
            let sink = requests.clone();
            let _sub = cx.subscribe(&panel, move |_, req: &BusinessRequest, _| sink.borrow_mut().push(req.clone()));
            let show = |page, cx: &mut App| panel.update(cx, |p, cx| p.show(page, cx));
            let reply = |op: &str, payload: Value, cx: &mut App| {
                let req = requests.borrow_mut().pop().unwrap();
                assert!(requests.borrow().is_empty());
                assert_eq!(req.params["operation"], op);
                panel.update(cx, |p, cx| p.receive(&Response { connection_epoch: 1, ticket: req.ticket,
                    id: req.ticket, method: req.method, result: Ok(json!({"payload":payload})) }, cx));
                req.params["args"].clone()
            };
            let home = json!({"entries":[{"id":"a","openedAt":8},{"id":"b","openedAt":8}],
                "recent":[{"projectId":"b","updatedAt":100}]});
            show(Video, cx);
            reply("home", json!({"entries":[{"id":"hidden","openedAt":0}]}), cx);
            assert!(requests.borrow().is_empty() && panel.read(cx).ready());
            show(Home, cx);
            reply("home", home.clone(), cx);
            assert!(requests.borrow().is_empty());
            show(Images, cx);
            assert_eq!(reply("open", json!({"error":"工程已移动"}), cx)["projectId"], "a");
            assert!(requests.borrow().is_empty() && panel.read(cx).error.is_some());

            show(Home, cx);
            show(Assets, cx);
            show(Video, cx);
            reply("home", home, cx);
            show(Nodes, cx);
            let opened = reply("open", json!({"project":{"id":"a","revision":2}}), cx);
            assert_eq!(opened["projectId"], "a");
            assert_eq!(panel.read(cx).page(), Nodes);
            assert_eq!(panel.read(cx).data["project"]["id"], "a");
            assert!(requests.borrow().is_empty());
            show(Home, cx);
            reply("home", json!({"entries":[{"id":"b","openedAt":12},{"id":"a","openedAt":8}]}), cx);
            show(Entities, cx);
            assert_eq!(reply("open", json!({"project":{"id":"a","revision":2}}), cx)["projectId"], "a");
            cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
        });
    }

    #[test]
    fn equal_names_stay_distinct_in_the_picker_and_gallery_after_reopening() {
        let mut entries = vec![json!({"id":"b", "name":"片", "file":"/z/project.oneironproj"}),
            json!({"id":"a", "name":"片", "file":"/a/project.oneironproj"})];
        let recent = [json!({"projectId":"a"}), json!({"projectId":"a","thumbnail":"new.png"}),
            json!({"projectId":"a","thumbnail":"old.png"})];
        let labels = project_labels(&entries, &recent);
        assert_eq!(labels["a"].cover, "new.png");
        assert!(labels["b"].cover.is_empty());
        assert_ne!(labels["a"].title, labels["b"].title);
        assert_eq!(project_list(&entries, true, 1, "片").indices, vec![1, 0]);
        entries.reverse();
        assert_eq!(labels["a"].title, project_labels(&entries, &[])["a"].title);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn film_keeps_its_ratio_and_projects_wrap_below_it_only_when_needed() {
        use crate::controls::content_glass::{self, Frame};
        use gpui::{MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, Render, WindowBounds,
            WindowOptions, bounds, point, size};

        struct Host(Entity<CreationPanel>, Frame);
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                content_glass::collect(self.0.clone(), self.1.clone(), true)
            }
        }

        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            content_glass::install(cx);
            for width in [2100., 2048., 1440., 1080., 840., 430.] {
                let frame = Frame::default();
                let panel = cx.new(|_| {
                    let mut p = CreationPanel::new(Default::default());
                    p.wire.set_scope(BusinessScope { target: None, epoch: 1, selection: 1, active: true });
                    p.enabled = true;
                    let limit = if width == 2048. { 1 } else { 8 };
                    p.settings = json!({"installed":true, "enabled":true, "recentLimit":limit});
                    let entries: Vec<_> = (0..12).map(|i| json!({"id":i.to_string(), "name":"短片",
                        "file":format!("/films/{i}/project.oneironproj"), "openedAt":i})).collect();
                    p.data = json!({"entries":entries, "recent":[
                        {"kind":"video", "projectId":"2", "id":"older", "name":"旧片", "updatedAt":1},
                        {"kind":"video", "projectId":"5", "id":"film", "name":"新片", "updatedAt":9}
                    ]});
                    p
                });
                let win = cx.open_window(WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds(Default::default(), size(px(width), px(1024.))))),
                    ..Default::default()
                }, |window, cx| {
                    let host = cx.new(|_| Host(panel.clone(), frame.clone()));
                    cx.new(|cx| gpui_base::Root::new(host, window, cx))
                }).unwrap();
                let opened = Rc::new(std::cell::RefCell::new(Vec::new()));
                let sink = opened.clone();
                let _sub = cx.subscribe(&panel, move |_, req: &BusinessRequest, _| sink.borrow_mut().push(req.params.clone()));
                gpui::AnyWindowHandle::from(win).update(cx, |_, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                    let cards: Vec<_> = frame.borrow().surfaces.iter().map(|(s, _)| s.surface)
                        .filter(|s| s.height >= 54.).collect();
                    assert!(cards.len() >= 2, "{width}: {cards:?}");
                    let film = cards[0];
                    let first = cards[1];
                    assert!((film.height - film.width / FILM_RATIO).abs() <= 1., "{film:?}");
                    assert!(first.width <= 560. && first.x + first.width <= width, "{width}: {cards:?}");
                    if width > 1000. {
                        assert!((film.width - first.width * 2.).abs() <= 2., "{width}: {cards:?}");
                        assert!(first.x > film.x + film.width && first.y == film.y, "{cards:?}");
                        if width >= 2048. {
                            assert_eq!((film.width, film.height), (1120., 480.));
                            assert_eq!(first.width, 560.);
                            assert_eq!(film.x, width - first.x - first.width);
                            assert_eq!(cards.len(), if width == 2048. { 2 } else { 7 }, "{cards:?}");
                            if width == 2100. { assert_eq!(cards[6].y + cards[6].height, film.y + film.height); }
                        }
                    } else {
                        assert!(film.width < width && first.y > film.y + film.height, "{cards:?}");
                    }
                    let target = if width == 1080. { film } else { first };
                    let position = point(px(target.x + target.width / 2.), px(target.y + target.height / 2.));
                    let button = MouseButton::Left;
                    window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button, position, click_count: 1, ..Default::default() }), cx);
                    window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position, click_count: 1, ..Default::default() }), cx);
                }).unwrap();
                let (id, page, object) = if width == 1080. { ("5", CreationPage::Video, "film") } else { ("11", CreationPage::Assets, "") };
                let opened = opened.borrow();
                assert_eq!(opened.len(), 1);
                assert_eq!(opened[0]["operation"], "open");
                assert_eq!(opened[0]["args"]["projectId"], id);
                assert_eq!(panel.read(cx).opening, Some((page, object.to_owned())));
            }
            cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
        });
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
