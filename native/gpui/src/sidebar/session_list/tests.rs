use super::super::FooterLayout;
use super::*;
use gpui::{App, Bounds, Global, Pixels, TextOverflow, WhiteSpace};

#[derive(Default)]
struct Measurements {
    rows: Vec<Bounds<Pixels>>,
    header: Pixels,
    clip: Bounds<Pixels>,
    built: Vec<SessionKey>,
    candidates: usize,
    record_slots: bool,
    heading_size: Pixels,
    project_size: Pixels,
    title_size: Pixels,
    title_clip_width: Pixels,
    title_left: Pixels,
    title_width: Pixels,
    title_truncates: bool,
    feature_font: Pixels,
    feature_clip: Bounds<Pixels>,
}
impl Global for Measurements {}

pub(super) fn measure_header(content: Div) -> Div {
    content.on_children_prepainted(|children, _, cx| {
        if cx.has_global::<Measurements>() {
            cx.global_mut::<Measurements>().header = children[0].size.height;
        }
    })
}

pub(super) fn measure_slots(rows: impl Iterator<Item = Bounds<Pixels>>, clip: Bounds<Pixels>, cx: &mut App) {
    if cx.has_global::<Measurements>() {
        let m = cx.global_mut::<Measurements>();
        m.built.clear();
        m.candidates = 0;
        if m.record_slots { m.rows = rows.collect(); }
        m.clip = clip;
    }
}

pub(super) fn record_candidates(count: usize, cx: &mut App) {
    if cx.has_global::<Measurements>() { cx.global_mut::<Measurements>().candidates = count; }
}

pub(super) fn record_row(row: &Row, cx: &mut App) {
    if let Row::Session { key, .. } = row && cx.has_global::<Measurements>() {
        cx.global_mut::<Measurements>().built.push(key.clone());
    }
}

pub(super) enum Label {
    Heading,
    Project,
    Title,
    FeatureSession,
}

pub(super) fn measure_label(label: Div, kind: Label) -> Div {
    label.on_children_prepainted(move |children, window, cx| {
        if !cx.has_global::<Measurements>() {
            return;
        }
        let m = cx.global_mut::<Measurements>();
        let style = window.text_style();
        let size = style.font_size.to_pixels(window.rem_size());
        match kind {
            Label::FeatureSession => {
                m.feature_font = size;
                m.feature_clip = window.content_mask().bounds;
            }
            Label::Heading => m.heading_size = size,
            Label::Project => m.project_size = size,
            Label::Title => {
                m.title_size = size;
                let clip = window.content_mask().bounds;
                m.title_clip_width = clip.size.width;
                m.title_left = clip.left();
                m.title_width = children[0].size.width;
                m.title_truncates = matches!(style.white_space, WhiteSpace::Nowrap)
                    && matches!(style.text_overflow, Some(TextOverflow::Truncate(_)));
            }
        }
    })
}

#[test]
fn session_span_includes_title_and_preserves_marker_position_at_every_depth() {
    for width in [117., 179., 180., 280., 416.] {
        let insets = Insets::new(width);
        for depth in 0..=insets.max_depth {
            let marker = insets.mark_x(depth);
            let (left, span) = session_span(width, marker);
            assert!((marker - left - SESSION_LEFT_PAD).abs() < 0.001);
            assert!((left + span - (width - 10.)).abs() < 0.001);
            assert_eq!(left + (marker - left), marker);
            let title_width = span - (marker - left) - MARK_BOX - MARK_GAP
                - (insets.gutter - SESSION_RIGHT_INSET).max(0.);
            assert!(title_width >= 55.99);
        }
    }
}

#[test]
fn session_slots_reserve_real_gap_without_changing_group_faces() {
    let mut tree = super::super::tree::Tree::demo();
    let rows = tree.display_rows();
    for row in &rows {
        if matches!(&row.row, Row::Session { .. }) {
            assert_eq!(face_height(&row.row), 46.);
            assert_eq!(row_height(&row.row), 52.);
            assert_eq!(row_height(&row.row) - face_height(&row.row), 6.);
        } else {
            assert_eq!(row_height(&row.row), face_height(&row.row));
        }
    }
    tree.toggle_disclosure(NodeKey::Branch("/demo/pion-feature"), false);
    tree.advance_disclosures(0.0675, false);
    let rows = tree.display_rows();
    let heights = occupied_heights(&rows);
    assert!(rows.iter().zip(heights).any(|(row, height)|
        matches!(&row.row, Row::Session { key: SessionKey::Local { cwd: "/demo/pion-feature", .. }, .. })
            && (height - 26.).abs() < 0.001));
}

#[test]
fn catalog_notice_preserves_selection_without_triggering_a_refresh() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.open_window(gpui::WindowOptions::default(), |window, cx| cx.new(|cx| {
            let mut view = SidebarView::new(window, cx, Default::default(), false);
            let path = "/fixture/project/session.jsonl";
            view.set_backend_sessions("/fixture/project", vec![(path.into(), "已保存".into())]);
            assert!(view.select_backend_route(Some(path)));
            assert!(view.sync_project_catalog_notice(Some("正在读取…"), false));
            assert!(!view.sync_project_catalog_notice(Some("正在读取…"), false));
            assert!(view.sync_project_catalog_notice(Some("已保留上次结果"), true));
            assert!(view.sync_project_catalog_notice(None, true));
            assert!(!view.take_project_catalog_refresh());
            assert_eq!(view.active_session().as_deref(), Some(path));
            view
        })).unwrap();
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}

#[test]
fn deep_rows_keep_title_space_at_rail_width() {
    for width in [117., 179., 180., 280., 416.] {
        let insets = Insets::new(width);
        assert!(insets.mark_x(0) >= 6.);
        assert_eq!(project_left(width), insets.gutter - 6.);
        assert!(insets.mark_x(4) > insets.mark_x(3));
        let title_room = width - insets.mark_x(usize::MAX) - MARK_BOX - insets.gutter;
        assert!(title_room - MARK_GAP >= 59.99);
        assert!(title_room - GROUP_MARK_GAP >= 64.99);
    }
}

#[test]
fn settled_session_list_clips_and_scrolls_above_the_measured_footer() {
    use super::super::SidebarState;
    use gpui::{WindowBounds, WindowOptions, point, size};

    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let mut compact_title_width = None;
        for (w, h, forced, partial) in [
            (390., 240., true, false),
            (390., 800., true, false),
            (1000., 800., false, false),
            (390., 499. + super::super::project::INITIAL_HEIGHT, false, true),
            (1000., 800., false, true),
        ] {
            cx.set_global(Measurements { record_slots: true, ..Default::default() });
            let shared: SidebarState = Default::default();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(gpui::bounds(
                    point(px(0.), px(0.)),
                    size(px(w), px(h)),
                ))),
                ..Default::default()
            };
            let handle = cx
                .open_window(options, |win, cx| {
                    cx.new(|cx| {
                        let mut view = SidebarView::new(win, cx, shared.clone(), forced);
                        view.start_in_sessions();
                        view.advance(win, true, false, false, cx);
                        if partial {
                            view.tree.toggle_disclosure(
                                NodeKey::Branch("/demo/pion-feature"),
                                false,
                            );
                            // Half of the 135 ms opening travel: a 35 px session-slot aperture.
                            view.tree.advance_disclosures(0.0675, false);
                        }
                        view
                    })
                })
                .unwrap();
            let view = handle.read(cx).unwrap();
            assert_eq!(view.preview_chat_route(), (false, String::new())); // No implied row selection.
            let scroll = view.session_scroll.native().bounds();
            let layout = FooterLayout::new(h);
            assert!((scroll.top().as_f32() - layout.content_top).abs() <= 1.);
            assert!((scroll.bottom().as_f32() - layout.content_bottom).abs() <= 1.);
            assert_eq!(
                scroll.size.width.as_f32(),
                (w - 250.).min(super::super::WIDE)
            );
            // Headless GPUI prepaints real bounds even though it emits no light.
            let m = cx.global::<Measurements>();
            let tools_height = super::super::project::INITIAL_HEIGHT;
            assert_eq!(m.header, px(48. + tools_height));
            let mut expected = vec![px(44.), px(42.), px(40.), px(52.), px(42.)];
            if partial {
                expected.push(px(26.));
                assert_eq!(m.feature_font, px(21.));
                assert!(m.feature_clip.size.height > px(0.));
                let expected_bottom = (scroll.top() + px(294. + tools_height)).min(scroll.bottom());
                assert!((m.feature_clip.bottom() - expected_bottom).as_f32().abs() <= 1.);
            }
            assert_eq!(
                m.rows.iter().map(|b| b.size.height).collect::<Vec<_>>(),
                expected
            );
            assert_eq!(m.heading_size, px(20.));
            // Occupied row slots remain measured across the whole scroll
            // extent; labels are prepainted only inside the actual clip.
            let row_visible = |index: usize| {
                let visible = m.rows[index].intersect(&scroll);
                visible.size.width > px(0.) && visible.size.height > px(0.)
            };
            assert_eq!(m.project_size, px(if row_visible(0) { 28. } else { 0. }));
            assert_eq!(m.title_size, px(if row_visible(1) { 21. } else { 0. }));
            assert!((m.clip.top() - scroll.top()).as_f32().abs() <= 1.);
            assert!((m.clip.bottom() - scroll.bottom()).as_f32().abs() <= 1.);
            let max = view.session_scroll.native().max_offset().y.as_f32();
            let content_height = tools_height + if partial { 304. } else { 278. };
            assert!((max - (content_height - scroll.size.height.as_f32()).max(0.)).abs() <= 1.);
            if h == 800. {
                assert!(m.title_truncates);
                if forced {
                    let left = (m.title_left - scroll.left()).as_f32();
                    assert!((43.25..=45.).contains(&left));
                    assert!(m.title_clip_width >= px(60.));
                    assert!(m.title_width <= m.title_clip_width + px(1.));
                    compact_title_width = Some(m.title_clip_width);
                } else {
                    assert!((m.title_left - scroll.left() - px(85.)).as_f32().abs() <= 1.);
                    assert!(m.title_width > compact_title_width.unwrap());
                }
            }

            handle
                .update(cx, |view, _, _| {
                    if partial {
                        view.tree.advance_disclosures(0., true);
                    } else {
                        view.tree.toggle(NodeKey::Branch("/demo/pion-feature"));
                    }
                    let key = view
                        .tree
                        .rows()
                        .into_iter()
                        .find_map(|row| match row {
                            Row::Session { key: key @ SessionKey::Local { cwd: "/demo/pion-feature", .. }, .. } => {
                                Some(key)
                            }
                            _ => None,
                        })
                        .unwrap();
                    view.select_session_row(&key);
                    let project = NodeKey::Project("/demo/pion");
                    view.tree.toggle(project.clone());
                    assert_eq!(view.session_row_count(), 2);
                    assert_eq!(
                        view.preview_chat_route(),
                        (false, "18:/demo/pion-feature/demo/sessions/sidebar".into())
                    );
                    view.tree.toggle(project);
                    assert_eq!(view.tree.selected(), Some(&key));
                    assert!(view.tree.rows().iter().any(|row| matches!(row,
                    Row::Session { key: visible, .. } if visible == &key)));
                })
                .unwrap();
        }
        cx.to_async()
            .spawn(async |cx| {
                cx.update(|cx| cx.quit());
            })
            .detach();
    });
}

#[test]
fn session_document_lights_follow_file_strokes_without_moving_the_title() {
    use crate::controls::content_glass::{Frame, collect};
    use crate::sidebar::{footer_unread::UnreadSessions, pending_navigation::{PendingCounts, PendingGroup, PendingRow, PendingScope}};
    const PATH: &str = "/fixture/session.jsonl";
    use pion_raytrace_lab::ui_material::UiLightShape;
    struct Host(gpui::Entity<SidebarView>, Frame);
    impl gpui::Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            collect(self.0.clone(), self.1.clone(), true)
        }
    }
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.set_global(Measurements::default());
        let frame = Frame::default();
        frame.borrow_mut().lighting = true;
        let handle = cx.open_window(Default::default(), |win, cx| {
            let sidebar = cx.new(|cx| {
                let mut view = SidebarView::new(win, cx, Default::default(), false);
                view.start_in_sessions();
                view.set_shell_style(true, 0., cx);
                view.set_backend_sessions("/fixture", vec![("route".into(), "Session".into())]);
                view.tree.bind_fixture_session("route", PATH);
                view
            });
            cx.new(|_| Host(sidebar, frame.clone()))
        }).unwrap();
        let sidebar = handle.read(cx).unwrap().0.clone();
        let title = |cx: &App| {
            let m = cx.global::<Measurements>();
            (m.title_left, m.title_clip_width)
        };
        let initial = title(cx);
        assert!(initial.0 > px(0.));
        let mut arrivals = UnreadSessions::default();
        arrivals.observe(&serde_json::json!({"entries":[{"cwd":"/fixture", "sessionPath":PATH, "generation":1}]}));
        let request = PendingRow {
            group: PendingGroup { scope: PendingScope { cwd: "/fixture".into(), path: PATH.into() }, token: 1,
                counts: PendingCounts { permissions: 1, questions: 0 } },
            jump: None, route: None, title: "Session".into(), unavailable: "",
        };
        let blue = [0.14, 0.66, 1.];
        let orange = [1., 0.23, 0.025];
        let red = [1., 0.013, 0.008];
        for (running, unread, pending, color) in [
            (true, false, false, Some(orange)), (true, true, false, Some(blue)), (true, true, true, Some(red)),
            (false, false, true, Some(red)), (false, true, false, Some(blue)), (false, false, false, None),
        ] {
            sidebar.update(cx, |view, cx| {
                view.running = true;
                view.project_session_facts("/fixture", [("route".into(), Some(running), None, None)]);
                view.set_session_indicators(if unread { arrivals.summary() } else { None }, None, cx);
                view.set_pending_rows(if pending { vec![request.clone()] } else { vec![] }, cx);
            });
            for (lights, reduced, forced) in [(true, false, false), (true, true, false), (false, false, false), (true, false, true)] {
                sidebar.update(cx, |view, cx| {
                    view.forced_colors = forced;
                    view.reduced = reduced;
                    view.set_ui_lights_enabled(lights, cx);
                    cx.notify();
                });
                cx.update_window(handle.into(), |_, win, cx| { win.refresh(); win.draw(cx).clear(cx); }).unwrap();
                assert_eq!(title(cx), initial);
                let light = color.filter(|_| lights && !forced);
                assert_eq!(sidebar.read(cx).shared.borrow().session_hover_tick, light.is_some() && running && !unread && !pending && !reduced);
                let lamps = &frame.borrow().lights;
                assert_eq!(lamps.len(), if light.is_some() { 6 } else { 0 });
                for lamp in lamps {
                    let UiLightShape::Segment { end, .. } = lamp.shape else { panic!("expected a document stroke") };
                    assert_eq!(Some(lamp.color), light);
                    assert!(lamp.center[0] < initial.0.as_f32() && end[0] < initial.0.as_f32());
                    assert!(lamp.center[0] == end[0] || lamp.center[1] == end[1]);
                }
            }
        }
        // A first send binds a path to the existing UUID card before discovery
        // supplies a registered row. The other session stays idle throughout.
        const DRAFT: &str = "local-draft:12345678-1234-4abc-8def-1234567890ab";
        sidebar.update(cx, |view, cx| {
            view.forced_colors = false;
            view.merge_backend_local_drafts(&[DRAFT.into()]);
            view.select_backend_route(Some(DRAFT));
            view.tree.bind_fixture_session("route", "/fixture/other.jsonl");
            view.set_session_indicators(None, Some(std::rc::Rc::new([PATH.to_owned()].into())), cx);
        });
        let sample = |cx: &mut App, now, count| {
            sidebar.update(cx, |view, cx| { view.now = now; cx.notify(); });
            cx.update_window(handle.into(), |_, win, cx| { win.refresh(); win.draw(cx).clear(cx); }).unwrap();
            let frame = frame.borrow();
            assert_eq!(frame.lights.len(), count);
            assert!(frame.lights.iter().all(|lamp| lamp.color == orange));
            assert_eq!(sidebar.read(cx).shared.borrow().session_hover_tick, count > 0);
            frame.lights.first().map(|lamp| lamp.power)
        };
        sample(cx, 0., 0);
        sidebar.update(cx, |view, _| {
            view.tree.bind_fixture_session(DRAFT, PATH);
        });
        let peak = sample(cx, 0., 6).unwrap();
        sidebar.update(cx, |view, _| {
            view.set_backend_sessions("/fixture", vec![("route".into(), "Session".into()), (DRAFT.into(), "已命名".into())]);
            view.project_session_facts("/fixture", [(DRAFT.into(), Some(true), None, None)]);
            view.select_backend_route(Some("route"));
        });
        assert!(sample(cx, 0.9, 6).unwrap() < peak);
        sidebar.update(cx, |view, cx| {
            view.set_session_indicators(None, Some(Default::default()), cx);
            view.project_session_facts("/fixture", [(DRAFT.into(), Some(false), None, None)]);
        });
        sample(cx, 1.8, 0);
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}

#[test]
fn child_rows_follow_the_exact_parent_and_use_independent_fold_and_click_targets() {
    use crate::child_sessions::ChildSessions;
    use gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput};
    use serde_json::json;
    let child = |id: &str, parent: &str, state: &str| json!({
        "id":id, "name":"同名任务", "backendId":"b", "runtimeId":"r", "parentToolCallId":"t",
        "cwd":"/p", "parentSessionPath":format!("/p/{parent}"), "parentSessionId":parent,
        "status":state, "truncated":false, "revision":1,
    });
    let mut children = ChildSessions::fixture(json!([child("a1","a","running"), child("a2","a","completed"),
        child("b1","b","failed"),child("x","other","starting")]));
    gpui_platform::headless().run(move |cx| {
        gpui_base::init(cx);
        cx.set_global(Measurements { record_slots: true, ..Default::default() });
        let handle = cx.open_window(Default::default(), |win, cx| cx.new(|cx| {
            let mut view = SidebarView::new(win, cx, Default::default(), false);
            view.start_in_sessions();
            view.set_shell_style(true, 0., cx);
            view.reduced = true;
            view.project.headless_row_actions = true;
            view.set_backend_sessions("/p", vec![("session:/p/a\0a".into(), "A".into()), ("session:/p/b\0b".into(), "B".into())]);
            view.select_backend_route(Some("session:/p/b\0b"));
            view.tree.set_children(&children);
            view
        })).unwrap();
        let view = handle.read(cx).unwrap();
        let rows = view.tree.rows();
        assert_eq!(rows.len(), 8);
        assert!(matches!(&rows[2], Row::Group { name, expanded: true, .. } if name == "子代理 · 2"));
        assert!(matches!(&rows[3], Row::Child { label, .. } if label.status == "运行中"));
        assert!(!view.row_menu_candidate(&rows[3]) && !view.can_sort(&rows[2]));
        let click = |index: usize, cx: &mut App| {
            let position = cx.global::<Measurements>().rows[index].center();
            cx.update_window(handle.into(), |_, win, cx| {
                win.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }), cx);
                win.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { position, button: MouseButton::Left, click_count: 1, ..Default::default() }), cx);
                win.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { position, button: MouseButton::Left, click_count: 1, ..Default::default() }), cx);
                win.draw(cx).clear(cx);
            }).unwrap();
        };
        click(3, cx);
        let view = handle.read(cx).unwrap();
        let selected = view.shared.borrow_mut().request_child.take().unwrap();
        assert_eq!(selected.id, "a1");
        assert!(view.shared.borrow().request_chat.is_none());
        assert_eq!(view.active_session().as_deref(), Some("session:/p/b\0b"));
        children.select(Some(selected.clone()));
        click(2, cx);
        handle.update(cx, |view, _, _| {
            view.tree.set_children(&children);
            let rows = view.tree.rows();
            assert_eq!(rows.len(), 6);
            assert!(matches!(&rows[5], Row::Child { label, .. } if label.key.id == "b1"));
            assert_eq!(view.tree.selected_child.as_ref(), Some(&selected));
            let draft = "local-draft:12345678-1234-4abc-8def-1234567890ab";
            let mut catalog = crate::project_catalog::CatalogReader::default();
            catalog.put_session(crate::project_catalog::CatalogSession {
                route: draft.into(), target: selected.parent.clone(), label: "A".into(),
                registered: false, mtime: None, tokens: None,
            });
            view.set_project_catalog(catalog.snapshot().unwrap(), &Default::default());
            assert!(view.select_backend_route(Some(draft)));
            assert!(matches!(&view.tree.rows()[2], Row::Group { expanded: false, .. }));
        }).unwrap();
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}

#[test]
fn expanded_catalog_builds_only_visible_rows_and_reuses_projection_on_scroll() {
    use super::super::benchmark::catalog;
    use gpui::{WindowBounds, WindowOptions, point, size};
    const COUNT: usize = 1024;
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.set_global(Measurements { record_slots: true, ..Default::default() });
        let handle = cx.open_window(WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(gpui::bounds(point(px(0.), px(0.)), size(px(1000.), px(800.))))),
            ..Default::default()
        }, |win, cx| cx.new(|cx| {
            let mut view = SidebarView::new(win, cx, Default::default(), false);
            view.start_in_sessions();
            view.set_shell_style(true, 0., cx);
            view.project.headless_row_actions = true;
            view.set_backend_sessions("/fixture", catalog(COUNT));
            view.select_backend_route(Some("/fixture/session-0002"));
            view
        })).unwrap();
        let view = handle.read(cx).unwrap();
        let plan = view.tree.row_plan("", 1.);
        assert_eq!(view.session_row_count(), COUNT + 2);
        let scroll = view.session_scroll.native();
        let old_max = scroll.max_offset().y;
        let initial = cx.global::<Measurements>().rows[0].top();
        let bar = crate::topbar::TOPBAR_HEIGHT;
        handle.update(cx, |view, win, cx| {
            view.set_shell_style(true, bar, cx);
            win.refresh();
        }).unwrap();
        cx.update_window(handle.into(), |_, win, cx| win.draw(cx).clear(cx)).unwrap();
        let view = handle.read(cx).unwrap();
        let max = scroll.max_offset().y;
        assert!(max > px(52_000.));
        assert_eq!(max, old_max + px(bar));
        assert_eq!(cx.global::<Measurements>().rows[0].top(), initial + px(bar));
        let footer = view.shared.borrow().footer_cover.unwrap();
        let viewport = scroll.bounds();
        assert_eq!(viewport.top(), px(0.));
        assert_eq!(viewport.bottom(), px(800.));
        assert_eq!(footer.left(), viewport.left() + px(23.));
        assert_eq!(footer.right(), viewport.right() - px(9.));
        assert_eq!(footer.bottom(), viewport.bottom() - px(12.));
        // At an arbitrary offset the 91px glass may contain two partial
        // faces. Finish with the first session fully behind it for hit testing.
        let aligned = cx.global::<Measurements>().rows[1].top() - px(8.);
        for y in [px(0.), max / 2., max, aligned] {
            scroll.set_offset(point(px(0.), -y));
            cx.update_window(handle.into(), |_, win, cx| {
                win.refresh();
                win.draw(cx).clear(cx);
            }).unwrap();
            let view = handle.read(cx).unwrap();
            assert!(std::rc::Rc::ptr_eq(&view.tree.row_plan("", 1.), &plan));
            assert_eq!(view.active_session().as_deref(), Some("/fixture/session-0002"));
            let m = cx.global::<Measurements>();
            assert!(m.candidates <= (m.clip.size.height.as_f32() / SESSION_SLOT).ceil() as usize + 2, "{} candidates for {COUNT} sessions", m.candidates);
            assert_eq!(m.rows.len(), COUNT + 1);
            let expected: Vec<_> = m.rows[1..].iter().enumerate().filter(|(_, slot)|
                slot.top() < m.clip.bottom() && slot.top() + px(SESSION_FACE_HEIGHT) > m.clip.top())
                .map(|(i, _)| format!("/fixture/session-{i:04}")).collect();
            assert!(!expected.is_empty());
            assert_eq!(m.built.iter().map(session_route).collect::<Vec<_>>(), expected);
            if y > px(0.) {
                assert_eq!(m.clip.top(), px(0.));
                assert!(m.rows[1..].iter().any(|b| b.top() < px(bar) && b.top() + px(SESSION_FACE_HEIGHT) > px(0.)));
            }
            assert_eq!(view.shared.borrow().footer_cover, Some(footer));
            if y == max {
                assert_eq!(expected.last().unwrap(), "/fixture/session-1023");
                assert!(m.rows.last().unwrap().bottom() <= footer.top());
            } else {
                assert!(m.rows.iter().any(|row| row.intersects(&footer)));
                assert!(m.rows.iter().any(|row| row.bottom() > footer.bottom() && row.top() < m.clip.bottom()));
            }
        }
        // Click through the same x column, first on the floating strip and
        // then on a session visible above it.
        let click = |position, cx: &mut App| cx.update_window(handle.into(), |_, win, cx| {
            use gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput};
            win.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }), cx);
            win.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left, position, click_count: 1, ..Default::default()
            }), cx);
            win.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left, position, click_count: 1, ..Default::default()
            }), cx);
        }).unwrap();
        let row = |cx: &App, inside: bool| cx.global::<Measurements>().rows.iter().enumerate().skip(1)
            .find(|(_, b)| if inside { b.intersects(&footer) } else {
                b.center().y < footer.top() && b.top() >= px(bar) + px(SESSION_SLOT)
            }).map(|(i, b)| (i - 1, *b)).unwrap();
        let hidden = cx.global::<Measurements>().rows[1];
        assert_eq!(hidden.top(), px(8.));
        assert!(hidden.bottom() <= px(bar));
        click(hidden.center(), cx);
        assert_eq!(handle.read(cx).unwrap().active_session().as_deref(), Some("/fixture/session-0002"));
        let (_, under) = row(cx, true);
        let (index, above) = row(cx, false);
        click(under.intersect(&footer).center(), cx);
        assert_eq!(handle.read(cx).unwrap().active_session().as_deref(), Some("/fixture/session-0002"));
        click(above.center(), cx);
        assert_eq!(handle.read(cx).unwrap().active_session(), Some(format!("/fixture/session-{index:04}")));
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}

#[test]
fn ordinary_selection_and_equal_directory_receipts_keep_scrolled_row_geometry() {
    use crate::project_catalog::{CatalogBranch, CatalogProject, CatalogSession, ProjectCatalog};
    use gpui::{WindowBounds, WindowOptions, point, size};
    use pion_native_dev::conversation_state::ConversationTarget;
    use std::{collections::BTreeMap, rc::Rc};
    use super::super::organizer::{OrganizerFolder, OrganizerLayout, OrganizerPlacement, SidebarOrganizerProjection};
    const CWD: &str = "/fixture/worktree";
    let path = |i| format!("/fixture/saved/{i}.jsonl");
    let route = move |i| format!("session:{}\0sdk-{i}", path(i));
    let rows = move || (0..32).map(|i| (route(i), format!("Saved {i}"))).collect();
    let mut catalog = ProjectCatalog { standalone: Default::default(), projects: vec![CatalogProject { cwd: CWD.into(), name: "Project".into(),
        topology_unavailable: false, branches: vec![CatalogBranch { cwd: CWD.into(), name: "main".into(), git_branch: true,
            unavailable: false, sessions: (0..32).map(|i| CatalogSession {
                target: ConversationTarget { cwd: CWD.into(), session_path: Some(path(i)), session_id: Some(format!("sdk-{i}")) },
                route: route(i), registered: true, label: format!("Saved {i}"), mtime: None, tokens: None,
            }).collect() }] }] };
    let org = SidebarOrganizerProjection { epoch: 1, cwd: CWD.into(), revision: 1, archived_paths: Default::default(),
        layout: OrganizerLayout { folders: vec![OrganizerFolder { id: "folder".into(), name: "Folder".into(),
            parent: None, collapsed: false, order: Some(0) }], placements: [(path(0), OrganizerPlacement {
                folder: Some("folder".into()), order: None,
            })].into() } };
    let folder = NodeKey::BackendFolder { cwd: Rc::from(CWD), id: Rc::from("folder") };
    let organizations = BTreeMap::from([(CWD.to_owned(), org.clone())]);
    gpui_platform::headless().run(move |cx| {
        gpui_base::init(cx);
        cx.set_global(Measurements { record_slots: true, ..Default::default() });
        let handle = cx.open_window(WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(gpui::bounds(point(px(0.), px(0.)), size(px(1000.), px(800.))))),
            ..Default::default()
        }, |win, cx| cx.new(|cx| {
            let mut view = SidebarView::new(win, cx, Default::default(), false);
            view.start_in_sessions();
            view.set_shell_style(true, 0., cx);
            view.set_backend_sessions(CWD, rows());
            view.set_project_catalog(&catalog, &organizations);
            view.set_organizer_owner(1, CWD, true);
            view.project_organizer(org.clone());
            view.tree.toggle(folder.clone()); // keep a manual fold, distinct from persisted open
            view.select_backend_route(Some(&route(1)));
            view
        })).unwrap();
        let draw = |cx: &mut App| {
            cx.update_window(handle.into(), |_, win, cx| { win.refresh(); win.draw(cx).clear(cx); }).unwrap();
        };
        let scroll = handle.read(cx).unwrap().session_scroll.native();
        let offset = point(px(0.), -scroll.max_offset().y);
        assert!(offset.y < px(0.));
        scroll.set_offset(offset);
        draw(cx);
        let view = handle.read(cx).unwrap();
        let plan = view.tree.row_plan("", 1.);
        let key = cx.global::<Measurements>().built.last().unwrap().clone();
        let before = cx.global::<Measurements>().rows.clone();
        let visible = cx.global::<Measurements>().built.clone();
        handle.update(cx, |view, _, cx| {
            view.select_session_row(&key);
            view.set_organizer_owner(1, CWD, false); // local selection awaiting ACK
            cx.notify();
        }).unwrap();
        draw(cx);
        assert_eq!(scroll.offset(), offset);
        assert_eq!(cx.global::<Measurements>().rows, before);
        assert!(Rc::ptr_eq(&handle.read(cx).unwrap().tree.row_plan("", 1.), &plan));

        handle.update(cx, |view, _, cx| {
            view.set_backend_sessions(CWD, rows());
            view.set_project_catalog(&catalog.clone(), &organizations);
            view.set_organizer_owner(1, CWD, true);
            view.project_organizer(SidebarOrganizerProjection { revision: 2, ..org });
            cx.notify();
        }).unwrap();
        draw(cx);
        let view = handle.read(cx).unwrap();
        assert_eq!(view.active_session().as_deref(), Some(route(31).as_str()));
        assert_eq!(view.tree.selected(), Some(&key));
        assert_eq!(scroll.offset(), offset);
        assert_eq!(cx.global::<Measurements>().rows, before);
        assert_eq!(cx.global::<Measurements>().built, visible);
        assert!(Rc::ptr_eq(&view.tree.row_plan("", 1.), &plan));
        assert!(view.tree.rows().iter().any(|row| matches!(row, Row::Group { key, expanded: false, .. } if key == &folder)));

        // A changed branch in the same directory still gets adopted.
        catalog.projects[0].branches[0].name = "renamed".into();
        handle.update(cx, |view, _, cx| { view.set_project_catalog(&catalog, &organizations); cx.notify(); }).unwrap();
        draw(cx);
        assert!(handle.read(cx).unwrap().tree.rows().iter().any(|row| matches!(row,
            Row::Group { name, .. } if &**name == "renamed")));
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}

#[test]
fn mouse_routes_surviving_and_partly_revealed_rows_but_rejects_a_hidden_or_replaced_press() {
    use super::super::{organizer::{OrganizerFolder, OrganizerLayout, OrganizerPlacement, SidebarOrganizerProjection}, tree::SessionFilter};
    use crate::project_catalog::{CatalogBranch, CatalogProject, ProjectCatalog};
    use gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput,
        WindowBounds, WindowOptions, point, size};
    const CWD: &str = "/fixture/worktree";
    const ROUTE: &str = "session:/fixture/saved.jsonl\0sdk";
    let rows = || vec![(ROUTE.into(), "Saved".into())];
    let mut catalog = ProjectCatalog { standalone: Default::default(), projects: vec![CatalogProject {
        cwd: CWD.into(), name: "Project".into(), topology_unavailable: false,
        branches: vec![CatalogBranch { cwd: CWD.into(), name: "main".into(), git_branch: true,
            unavailable: false, sessions: vec![crate::project_catalog::CatalogSession {
                target: pion_native_dev::conversation_state::ConversationTarget { cwd: CWD.into(),
                    session_path: Some("/fixture/saved.jsonl".into()), session_id: Some("sdk".into()) },
                route: ROUTE.into(), registered: true, label: "Saved".into(), mtime: None, tokens: None,
            }] }],
    }] };
    gpui_platform::headless().run(move |cx| {
        gpui_base::init(cx);
        cx.set_global(Measurements { record_slots: true, ..Default::default() });
        let handle = cx.open_window(WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(gpui::bounds(point(px(0.), px(0.)), size(px(1000.), px(800.))))),
            ..Default::default()
        }, |win, cx| cx.new(|cx| {
            let mut view = SidebarView::new(win, cx, Default::default(), false);
            view.start_in_sessions();
            view.project.headless_row_actions = true;
            view.set_backend_sessions(CWD, rows());
            view.set_project_catalog(&catalog, &Default::default());
            view
        })).unwrap();
        let draw = |cx: &mut App| cx.update_window(handle.into(), |_, win, cx| {
            win.refresh();
            win.draw(cx).clear(cx);
        }).unwrap();
        let dispatch = |cx: &mut App, position, down, shift| cx.update_window(handle.into(), |_, win, cx| {
            let modifiers = gpui::Modifiers { shift, ..Default::default() };
            win.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, modifiers, ..Default::default() }), cx);
            win.dispatch_event(if down {
                PlatformInput::MouseDown(MouseDownEvent { position, modifiers, button: MouseButton::Left, click_count: 1, ..Default::default() })
            } else {
                PlatformInput::MouseUp(MouseUpEvent { position, modifiers, button: MouseButton::Left, click_count: 1, ..Default::default() })
            }, cx);
        }).unwrap();
        let mouse = |cx: &mut App, position, down| dispatch(cx, position, down, false);
        let slot = |cx: &App| cx.global::<Measurements>().rows[2];
        let clear_selection = |cx: &mut App| handle.update(cx, |view, _, cx| {
            view.select_backend_route(None);
            view.shared.borrow_mut().request_chat = None;
            cx.notify();
        }).unwrap();
        let assert_route = |cx: &App, expected| {
            let view = handle.read(cx).unwrap();
            assert_eq!(view.active_session().as_deref(), expected);
            assert_eq!(view.shared.borrow().request_chat.as_ref().and_then(|request| request.route.as_deref()), expected);
        };

        use crate::sidebar::{CreateIntent, CreateKind};
        use std::{cell::RefCell, rc::Rc};
        let sidebar = handle.update(cx, |view, _, cx| {
            view.set_backend_interactive(true);
            cx.notify();
            cx.entity()
        }).unwrap();
        let created = Rc::new(RefCell::new(Vec::new()));
        let seen = created.clone();
        let _events = cx.subscribe(&sidebar, move |_, intent: &CreateIntent, _| {
            seen.borrow_mut().push((intent.cwd.clone(), intent.kind));
        });
        draw(cx);
        for (index, inset, kind) in [(0, 21., CreateKind::Branch), (0, 54., CreateKind::Folder), (1, 21., CreateKind::Folder)] {
            let row = cx.global::<Measurements>().rows[index];
            let at = point(row.right() - px(inset), row.center().y);
            mouse(cx, at, true);
            mouse(cx, at, false);
            draw(cx);
            let events = created.take();
            assert_eq!(events.len(), 1, "group {index} at {at:?}");
            assert!(events[0].0 == CWD && events[0].1 == kind);
            assert_route(cx, None);
        }
        for (filter, running, title) in [(SessionFilter::Idle, false, "Idle rename"),
            (SessionFilter::Running, true, "Running rename")] {
            handle.update(cx, |view, _, cx| {
                view.tree.set_filter(filter);
                let paths = running.then(|| "/fixture/saved.jsonl".to_owned()).into_iter().collect();
                view.set_session_indicators(None, Some(Rc::new(paths)), cx);
                cx.notify();
            }).unwrap();
            draw(cx);
            let row = slot(cx);
            let press = point(row.center().x, row.top() + px(15.));
            mouse(cx, press, true);
            handle.update(cx, |view, _, cx| {
                assert!(!view.set_project_catalog(&catalog.clone(), &Default::default()));
                catalog.projects[0].branches[0].name = title.into();
                assert!(view.set_project_catalog(&catalog, &Default::default()));
                catalog.projects[0].branches[0].sessions[0].label = title.into();
                catalog.projects[0].branches[0].sessions[0].tokens = Some(10);
                assert!(view.set_project_catalog(&catalog, &Default::default()));
                view.set_backend_interactive(false);
                cx.notify();
            }).unwrap();
            draw(cx);
            mouse(cx, press, false);
            assert_route(cx, Some(ROUTE));
            clear_selection(cx);
        }

        handle.update(cx, |view, _, cx| { view.tree.set_filter(SessionFilter::All); cx.notify(); }).unwrap();
        draw(cx);
        let row = slot(cx);
        // This point was on the full face but will be clipped at release.
        mouse(cx, point(row.center().x, row.top() + px(40.)), true);
        let branch = NodeKey::BackendBranch(CWD.into());
        handle.update(cx, |view, _, cx| {
            view.tree.toggle_disclosure(branch.clone(), true);
            view.tree.toggle_disclosure(branch, false);
            view.tree.advance_disclosures(0.0675, false);
            cx.notify();
        }).unwrap();
        draw(cx);
        let row = slot(cx);
        assert_eq!(row.size.height, px(26.));
        mouse(cx, row.center(), false);
        assert_route(cx, None);
        let outside = point(row.center().x, row.bottom() + px(5.));
        mouse(cx, outside, true);
        mouse(cx, outside, false);
        assert_route(cx, None);
        mouse(cx, row.center(), true);
        mouse(cx, row.center(), false);
        assert_route(cx, Some(ROUTE));

        clear_selection(cx);
        handle.update(cx, |view, _, cx| { view.tree.advance_disclosures(0., true); cx.notify(); }).unwrap();
        draw(cx);
        let press = slot(cx).center();
        for replacement in [Vec::new(), vec![("session:/fixture/saved.jsonl\0new-id".into(), "Saved".into())]] {
            mouse(cx, press, true);
            handle.update(cx, |view, _, cx| {
                // Consume real removal or ID replacement before the same key reappears.
                view.set_backend_sessions(CWD, replacement);
                view.set_backend_sessions(CWD, rows());
                cx.notify();
            }).unwrap();
            draw(cx);
            mouse(cx, press, false);
            assert_route(cx, None);
        }

        const PATH: &str = "/fixture/saved.jsonl";
        const ROOT_ROUTE: &str = "session:/fixture/root.jsonl\0root";
        let mut organizer = SidebarOrganizerProjection { epoch: 1, cwd: CWD.into(), revision: 1,
            archived_paths: Default::default(), layout: OrganizerLayout {
                folders: vec![OrganizerFolder { id: "folder".into(), name: "Folder".into(), parent: None,
                    collapsed: false, order: None }],
                placements: [(PATH.into(), OrganizerPlacement { folder: Some("folder".into()), order: None })].into(),
            } };
        handle.update(cx, |view, _, cx| {
            view.set_backend_interactive(true);
            view.set_backend_sessions(CWD, vec![(ROOT_ROUTE.into(), "Root row".into()), (ROUTE.into(), "Saved".into())]);
            view.set_organizer_owner(1, CWD, true);
            assert!(view.project_organizer(organizer.clone()));
            cx.notify();
        }).unwrap();
        draw(cx);
        for (index, expected) in [(4, None), (2, Some(ROOT_ROUTE))] {
            let press = cx.global::<Measurements>().rows[index].center();
            mouse(cx, press, true);
            handle.update(cx, |view, _, cx| {
                assert!(view.row_press.is_some());
                // No frame between closing and reopening the folder.
                for collapsed in [true, false] {
                    organizer.revision += 1;
                    organizer.layout.folders[0].collapsed = collapsed;
                    assert!(view.project_organizer(organizer.clone()));
                    assert_eq!(view.row_press.is_some(), expected.is_some());
                }
                cx.notify();
            }).unwrap();
            draw(cx);
            mouse(cx, press, false);
            assert_route(cx, expected);
        }
        // Exercise capture across buttons, using the real measured faces and an aged hold.
        use crate::sidebar::organizer::{SessionMenuIntent, SidebarPatch};
        let moves = Rc::new(RefCell::new(Vec::new()));
        let moved = moves.clone();
        let _moves = cx.subscribe(&sidebar, move |_, intent: &SessionMenuIntent, _| {
            moved.borrow_mut().push((intent.route.clone(), intent.drop_target.clone().unwrap().id));
        });
        sidebar.update(cx, |view, _| view.project_row_menu_sources(Some(1), CWD, None));
        let patches = Rc::new(RefCell::new(Vec::new()));
        let sink = patches.clone();
        let _patches = cx.subscribe(&sidebar, move |_, patch: &SidebarPatch, _| {
            sink.borrow_mut().push(patch.change.clone());
        });
        let drag = |cx: &mut App, from: usize, to: usize, after: Option<bool>, held: bool| {
            draw(cx);
            let origin = cx.global::<Measurements>().rows[from].center();
            let target = cx.global::<Measurements>().rows[to];
            let position = point(target.center().x, match after {
                Some(true) => target.bottom() - px(10.), Some(false) => target.top() + px(10.), None => target.center().y,
            });
            mouse(cx, origin, true);
            if held {
                handle.update(cx, |view, _, _| {
                    view.row_drag.as_mut().unwrap().start -= crate::topbar::HOLD;
                }).unwrap();
            }
            draw(cx);
            cx.update_window(handle.into(), |_, win, cx| {
                win.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent {
                    position, pressed_button: Some(MouseButton::Left), ..Default::default()
                }), cx);
                win.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
                    position, button: MouseButton::Left, click_count: 1, ..Default::default()
                }), cx);
            }).unwrap();
            assert_route(cx, Some(ROOT_ROUTE));
            patches.take()
        };
        assert!(drag(cx, 2, 3, Some(true), false).is_empty());
        assert!(!sidebar.read(cx).sorting.enabled);
        assert!(drag(cx, 2, 4, Some(true), true).is_empty(), "different parent");
        assert!(sidebar.read(cx).sorting.enabled);
        let expected = serde_json::json!({"type":"reorderItems","cwd":CWD,"items":[
            {"kind":"folder","id":"folder"},{"kind":"session","path":"/fixture/root.jsonl"}]});
        assert_eq!(drag(cx, 2, 3, Some(true), true), vec![expected.clone()]);
        assert_eq!(drag(cx, 3, 2, Some(false), true), vec![expected]);
        assert!(moves.borrow().is_empty());
        assert!(drag(cx, 2, 3, None, true).is_empty());
        assert!(drag(cx, 4, 1, None, true).is_empty());
        assert_eq!(moves.take(), vec![(ROOT_ROUTE.to_owned(), Some("folder".to_owned())), (ROUTE.to_owned(), None)]);
        sidebar.update(cx, |view, cx| assert!(view.exit_sorting(cx)));
        for _ in 0..2 {
            draw(cx);
            let folder = cx.global::<Measurements>().rows[3].center();
            mouse(cx, folder, true);
            mouse(cx, folder, false);
            assert!(patches.take().is_empty(), "folding only updates memory");
            handle.update(cx, |view, _, cx| { view.tree.advance_disclosures(0., true); cx.notify(); }).unwrap();
        }
        handle.update(cx, |view, _, _| {
            use std::time::{Duration, Instant};
            let now = Instant::now();
            assert!(!view.folds_due(now + Duration::from_secs(2)));
            assert!(view.folds_due(now + Duration::from_secs(3)));
            // A newer click also restarts the deadline for pending folders.
            view.project.favorites_open = false;
            view.defer_layout_fold();
            view.project.favorites_open = true;
            view.defer_layout_fold();
            assert!(!view.folds_due(now));
            let (layout, folds) = view.take_folds(); // Close can take the batch early.
            assert_eq!(serde_json::to_value(layout.unwrap()).unwrap()["favorites_closed"], false);
            assert_eq!(folds.len(), 1);
            assert_eq!(folds[0].cwd, CWD);
            assert_eq!(folds[0].change, serde_json::json!({
                "type":"setFolderCollapsed","id":"folder","collapsed":false
            }));
            assert!(!view.folds_due(now + Duration::from_secs(10)));
            let (layout, folds) = view.take_folds();
            assert!(layout.is_none() && folds.is_empty());
        }).unwrap();
        // Shift adds a single row, including when promoting a previous selection.
        for (index, shift, active, count) in [
            (4, true, ROUTE, 2), (2, true, ROOT_ROUTE, 2), (2, false, ROOT_ROUTE, 1),
        ] {
            draw(cx);
            let press = cx.global::<Measurements>().rows[index].center();
            dispatch(cx, press, true, shift);
            dispatch(cx, press, false, shift);
            assert_route(cx, Some(active));
            let tree = &handle.read(cx).unwrap().tree;
            assert_eq!(tree.sessions().iter().filter(|s| tree.is_selected(&s.key)).count(), count);
        }
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}

#[test]
fn nested_close_retains_extent_and_reversal_keeps_the_displayed_clip() {
    let mut tree = super::super::tree::Tree::demo();
    let project = NodeKey::Project("/demo/pion");
    let branch = NodeKey::Branch("/demo/pion");
    let folder = NodeKey::Folder {
        cwd: "/demo/pion",
        id: "design",
    };
    tree.toggle(folder.clone());
    let before = occupied_heights(&tree.display_rows());
    tree.toggle_disclosure(branch, false);
    assert_eq!(occupied_heights(&tree.display_rows()), before);
    tree.advance_disclosures(0.055, false);
    let clipped = occupied_heights(&tree.display_rows());
    assert!(clipped.iter().sum::<f32>() < before.iter().sum());
    assert_eq!(clipped[2], 40.); // The folder header is still fully drawn.
    assert!(!tree.target_contains(&tree.display_rows()[2].row, ""));

    tree.toggle_disclosure(project.clone(), false);
    tree.advance_disclosures(0.02, false);
    let nested = occupied_heights(&tree.display_rows());
    assert!(nested.iter().sum::<f32>() < clipped.iter().sum());
    tree.toggle_disclosure(project, false);
    assert_eq!(occupied_heights(&tree.display_rows()), nested);
    tree.advance_disclosures(1., false);
    assert!(!tree.disclosures_moving());
    assert!(tree.target_contains(&tree.display_rows()[1].row, ""));
    assert_eq!(occupied_heights(&tree.display_rows()), [44., 42., 42.]);
}
