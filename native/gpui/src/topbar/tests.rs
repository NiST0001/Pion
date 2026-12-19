use super::*;

#[test]
fn indicator_reflow_retires_old_absolute_projection_only_when_geometry_changes() {
    let surface = glass_layout([120., 0.], [900., 91.], [1280., 720.]);
    assert!(!indicator_layout_changed(surface, surface));
    for next in [
        glass_layout([120., 0.], [1000., 91.], [1380., 720.]),
        glass_layout([120., 0.], [900., 91.], [1280., 900.]),
        glass_layout([200., 0.], [820., 91.], [1280., 720.]),
        None,
    ] {
        assert!(indicator_layout_changed(surface, next));
    }
}

#[test]
fn profile_keyboard_reaches_all_peer_tabs() {
    assert_eq!(&PROFILE_TABS[..2], &[TabId::Chat, TabId::Tasks]);
    let order = model::reorder(PROFILE_TABS, PROFILE_TABS.len() - 1, 0);
    for (key, tab) in ["1", "2", "3", "4", "5", "6", "7", "8"].into_iter().zip(order) {
        assert_eq!(profile_key(order, TabId::Chat, key, true), Some(tab));
    }
    for (i, tab) in order.into_iter().enumerate() {
        assert_eq!(profile_step(order, tab, false), order[(i + 1) % order.len()]);
        assert_eq!(profile_step(order, tab, true), order[(i + order.len() - 1) % order.len()]);
    }
    assert_eq!(profile_key(order, TabId::Chat, "9", true), None);
    assert_eq!(profile_key(order, TabId::Chat, "left", false), Some(TabId::BotStatus));
    assert_eq!(profile_key(order, TabId::BotStatus, "right", false), Some(TabId::Chat));
    assert_eq!(profile_key(order, TabId::Review, "home", false), Some(TabId::BotStatus));
    assert_eq!(profile_key(order, TabId::Terminal, "end", false), Some(TabId::GitTree));
}

#[test]
fn sixth_tab_can_preview_reorder_then_drop_at_a_real_pane_edge() {
    let dock = DockHandle::default();
    dock.use_profile();
    dock.measure(Bounds { origin: point(px(416.), px(91.)), size: gpui::size(px(1000.), px(800.)) });
    dock.enabled(true);
    let tab = PROFILE_TABS[5];
    let start = [870., 40.];
    let left_slot = [456., 40.];
    let edge = point(px(1330.), px(491.));
    let click = Duration::from_millis(100);
    let hold = Duration::from_millis(400);
    let press = || Gesture::new(tab, 5, start, Duration::ZERO);
    assert_eq!(press().release(click, start, Target::Slot(5)), Release::Click(tab));
    assert_eq!(press().release(hold, coords(edge), Target::Content), Release::Cancel);

    dock.begin(tab);
    let mut drag = press();
    assert!(drag.motion(hold, left_slot, Target::Slot(0)));
    assert_eq!(drag.displayed(PROFILE_TABS), model::reorder(PROFILE_TABS, 5, 0));
    assert!(drag.motion(hold, coords(edge), Target::Content));
    assert_eq!(drag.displayed(PROFILE_TABS), PROFILE_TABS);
    assert!(dock.hover(tab, edge));
    assert!(dock.take_commit().is_none());
    dock.cancel();
    assert!(dock.hint().is_none());
    assert!(!dock.drop_at(tab, edge));

    dock.begin(tab);
    let mut drag = press();
    assert!(drag.motion(hold, coords(edge), Target::Content));
    assert_eq!(drag.release(hold, coords(edge), Target::Content), Release::Dock(tab));
    assert!(dock.drop_at(tab, edge));
    assert!(dock.pane_visible(tab));
    assert_eq!(dock.take_commit().unwrap().dividers().len(), 1);
}

#[test]
fn window_shortcuts_match_only_their_exact_chords() {
    let control = |key| WindowControl::for_key(&gpui::Keystroke::parse(key).unwrap());
    assert_eq!(control("ctrl-shift-f9"), Some(WindowControl::Minimize));
    assert_eq!(control("ctrl-shift-f10"), Some(WindowControl::ToggleMaximize));
    for key in ["f9", "ctrl-f10", "alt-shift-f9", "ctrl-alt-shift-f10", "f12"] {
        assert_eq!(control(key), None);
    }
}

#[test]
fn commits_page_ownership_before_another_layout_or_release() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let commits = Rc::new(RefCell::new(Vec::new()));
        let log = commits.clone();
        let window = cx.open_window(gpui::WindowOptions::default(), |window, cx| {
            cx.new(|cx| TopbarView::new(window, cx, TopbarState::default(), false, DockHandle::default(),
                Box::new(move |tab, _, _| log.borrow_mut().push(tab)),
                Box::new(|_, _, _| panic!("tab selection requested window close"))))
        }).unwrap();
        gpui::AnyWindowHandle::from(window).update(cx, |root, window, cx| {
            let tabs = root.downcast::<TopbarView>().ok().unwrap();
            tabs.update(cx, |tabs, cx| {
                for (i, tab) in [TabId::Memory, TabId::Status, TabId::Chat].into_iter().enumerate() {
                    tabs.select(tab, window, cx);
                    tabs.select(tab, window, cx);
                    assert_eq!(commits.borrow().len(), i + 1);
                    assert_eq!(commits.borrow().last(), Some(&tab));
                }
                // A successful dock can change layout while the same page stays selected.
                tabs.publish_selection(TabId::Chat, window, cx);
                assert_eq!(tabs.selected_tab(), TabId::Chat);
                assert_eq!(commits.borrow().len(), 4);
                assert!(tabs.shared.borrow().pending_committed_order.is_none());
            });
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn window_close_uses_its_own_callback_and_rejects_secondary_releases() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let calls = Rc::new(RefCell::new(Vec::new()));
        let log = calls.clone();
        let window = cx.open_window(gpui::WindowOptions::default(), |window, cx| {
            cx.new(|cx| TopbarView::new(window, cx, TopbarState::default(), false, DockHandle::default(),
                Box::new(|_, _, _| panic!("window close requested tab selection")),
                Box::new(move |owner, _, _| log.borrow_mut().push(owner.entity_id()))))
        }).unwrap();
        gpui::AnyWindowHandle::from(window).update(cx, |root, window, cx| {
            let tabs = root.downcast::<TopbarView>().ok().unwrap();
            let click = |down, up| ClickEvent::Mouse(gpui::MouseClickEvent {
                down: MouseDownEvent { button: down, ..Default::default() },
                up: MouseUpEvent { button: up, ..Default::default() },
            });
            tabs.update(cx, |tabs, cx| {
                tabs.activate_close(&click(MouseButton::Right, MouseButton::Right), window, cx);
                tabs.activate_close(&click(MouseButton::Left, MouseButton::Right), window, cx);
                assert!(calls.borrow().is_empty());
                tabs.activate_close(&click(MouseButton::Left, MouseButton::Left), window, cx);
                assert_eq!(&*calls.borrow(), &[cx.entity_id()]);
            });
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn trapezoid_projects_through_resized_measured_slots() {
    let glass = |w| glass_layout([117.0, 0.0], [w, TOPBAR_HEIGHT], [800.0, 600.0]).unwrap();
    let wide = [127.0, 215.0, 303.0].map(|x| Slot::measure(x, 0.0, 88.0));
    let narrow = [127.0, 151.0, 175.0].map(|x| Slot::measure(x, 0.0, 24.0));
    let first = project(&wide, 0.0).lamp(glass(284.0), None).unwrap();
    assert_eq!(first.trapezoid_corners().unwrap(), [[147.0,85.5], [195.0,85.5], [211.0,91.0], [131.0,91.0]]);
    assert_eq!(project(&wide, 1.5).lamp(glass(284.0), None).unwrap().center, [303.0, 88.25]);
    assert_eq!(project(&narrow, 1.5).lamp(glass(92.0), None).unwrap().center, [175.0, 88.5]);
    assert_eq!(project(&narrow, 2.0).lamp(glass(92.0), None).unwrap().center, [187.0, 88.5]);
    let tab = project(&narrow, 0.0).lamp(glass(92.0), None).unwrap();
    assert_eq!(tab.trapezoid_corners().unwrap()[2..], [[149.0,91.0], [129.0,91.0]]);
    let clipped = Slot::measure(77.0, 0.0, 88.0).lamp(glass(92.0), None).unwrap();
    assert_eq!(clipped.trapezoid_corners().unwrap(), [[118.6,89.0], [123.4,89.0], [125.0,91.0], [117.0,91.0]]);
    // A 1px forced-colors border leaves the same seating and polygon height.
    let bordered = Slot::measure(127.0, 1.0, 88.0).lamp(glass(284.0), None).unwrap();
    assert_eq!(bordered.trapezoid_corners(), first.trapezoid_corners());
    for light in [bordered, tab, clipped] {
        let silhouette = high_contrast_tab(light).unwrap().bounds;
        let [top_left, _, foot, foot_left] = light.trapezoid_corners().unwrap();
        assert!((silhouette.origin.y.as_f32() - top_left[1]).abs() < 0.01);
        assert!((silhouette.bottom().as_f32() - foot[1]).abs() < 0.01);
        assert!(silhouette.origin.x.as_f32() > foot_left[0] && silhouette.right().as_f32() < foot[0]);
    }
    assert!(Slot::measure(0.0, 0.0, 88.0).lamp(glass(92.0), None).is_none());
    assert!(Slot::measure(127.0, 0.0, 88.0).lamp(glass(284.0), Some([180., 284.])).is_none());
}

#[test]
fn trapezoid_refits_height_in_short_clipped_and_inset_slots() {
    let slot = Slot::measure(127.0, 21.0, 88.0);
    let short = glass_layout([117.0, 20.0], [108.0, 13.0], [800.0, 600.0]).unwrap();
    let corners = |glass| slot.lamp(glass, None).unwrap().trapezoid_corners().unwrap();
    assert_eq!(corners(short), [[147.0,27.5], [195.0,27.5], [211.0,33.0], [131.0,33.0]]);
    assert_eq!(corners(GlassSurface { viewport_height: 26.25, ..short }),
        [[147.0,21.0], [195.0,21.0], [211.0,26.25], [131.0,26.25]]);
    assert_eq!(corners(GlassSurface { viewport_height: 22.0, ..short })[2][1], 22.0);
    assert!(slot.lamp(GlassSurface { viewport_height: 21.0, ..short }, None).is_none());
}

#[test]
fn hit_testing_uses_current_measured_slots_and_viewport() {
    let slot = |x, width| Bounds { origin: point(px(x), px(8.)), size: gpui::size(px(width), px(16.)) };
    let layout = Layout {
        slots: std::array::from_fn(|i| match i { 0 => slot(12., 9.), 1 => slot(21., 0.), 2 => slot(25., 10.), _ => slot(0., 0.) }),
        clip: None,
        bar: slot(10., 25.),
        viewport: gpui::size(px(30.), px(28.)),
        scale: 1.,
    };
    let hit = |x, y| layout.hit(point(px(x), px(y)));
    assert_eq!(hit(20., 12.), Some(0));
    assert_eq!(hit(21., 12.), None); // Zero-width slot and gap.
    assert_eq!(hit(25., 12.), Some(2));
    assert_eq!(hit(30., 12.), None); // Viewport clips the last slot.
    assert_eq!(hit(20., 24.), None);
    let target = |x, y| layout.target(point(px(x), px(y)));
    assert_eq!(target(20., 12.), Target::Slot(0));
    assert_eq!(target(21., 12.), Target::Neither);
    assert_eq!(target(20., 24.), Target::Content);
    assert_eq!(target(5., 24.), Target::Neither);
    assert_eq!(target(20., 28.), Target::Neither);
    let clipped = Layout { clip: Some(slot(15., 12.)), ..layout };
    assert_eq!(clipped.hit(point(px(14.), px(12.))), None);
    assert_eq!(clipped.hit(point(px(15.), px(12.))), Some(0));
    assert_eq!(clipped.hit(point(px(26.), px(12.))), Some(2));
    assert_eq!(clipped.hit(point(px(27.), px(12.))), None);
    assert_eq!(clipped.target(point(px(27.), px(24.))), Target::Content);
}

#[test]
fn held_title_scope_is_padded_and_clipped_to_mask_and_slot() {
    let rect = |x, y, w, h| Bounds { origin: point(px(x), px(y)), size: gpui::size(px(w), px(h)) };
    let title = rect(19., 30., 34., 22.);
    let mask = rect(20., 0., 100., 91.);
    let slot = rect(16., 0., 38., 91.);
    assert_eq!(HeldTitle::measured(title, mask, slot, 0.7), Some(HeldTitle {
        bounds: [20., 28., 54., 54.], strength: 0.7,
    }));
    assert!(HeldTitle::measured(rect(54., 30., 34., 22.), mask, slot, 0.7).is_none());
}

#[test]
fn split_and_close_keep_the_full_tab_strip_and_shortcuts() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let dock = DockHandle::default();
        dock.use_profile();
        dock.measure(Bounds::new(point(px(0.), px(91.)), gpui::size(px(1200.), px(800.))));
        dock.enabled(true);
        let selection = dock.clone();
        let win = cx.open_window(gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(Bounds::new(
                point(px(0.), px(0.)), gpui::size(px(1500.), px(900.))))),
            ..Default::default()
        }, |window, cx| cx.new(|cx| {
            let mut view = TopbarView::new(window, cx, TopbarState::default(), false, dock.clone(),
                Box::new(move |tab, _, _| selection.select(tab)), Box::new(|_, _, _| unreachable!()));
            view.headless_presented = true;
            view.set_oneiron(true, false, false, cx);
            view
        })).unwrap();
        gpui::AnyWindowHandle::from(win).update(cx, |root, window, cx| {
            let tabs = root.downcast::<TopbarView>().ok().unwrap();
            let layout = |window: &mut Window, cx: &mut gpui::App| {
                window.refresh(); window.draw(cx).clear(cx);
                tabs.read(cx).measured.borrow().unwrap()
            };
            let id = PROFILE_TABS[6];
            dock.begin(id);
            assert!(dock.drop_at(id, point(px(1170.), px(450.))));
            tabs.update(cx, |v, cx| {
                v.publish_selection(id, window, cx);
                v.advance(window, true, false, false, cx);
            });
            let split = layout(window, cx);
            for (i, slot) in split.slots[..PROFILE_TABS.len()].iter().enumerate() {
                if PROFILE_TABS[i].bot_child() { assert!(slot.is_empty()); continue; }
                assert_eq!(split.hit(slot.center()), Some(i));
            }
            assert_eq!(model::shortcut(tabs.read(cx).tab_order(), id, "1", true, false), Some(TabId::Chat));
            let before = dock.projection().panels();
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            for (x, slot) in [(100., 0), (1100., 6), (600., 6), (100., 0)] {
                tabs.update(cx, |v, cx| v.activate_pane_at(point(px(x), px(450.)), window, cx));
                assert_eq!(layout(window, cx).slots, split.slots);
                assert_eq!(tabs.read(cx).selected_tab(), PROFILE_TABS[slot]);
                assert_eq!(dock.projection().panels(), before);
                assert!(focus.is_focused(window));
                let state = tabs.read(cx).shared.borrow();
                assert_eq!(state.lights.len(), 1);
                // 16 px inset plus the radius of the 3 px round cap.
                assert!((state.lights[0].center[0] - split.slots[slot].left().as_f32() - 17.5).abs() < 0.1);
            }
            assert_eq!(dock.close_pane(1, id), Some(TabId::Chat));
            assert_eq!(layout(window, cx).slots, split.slots);

            tabs.update(cx, |v, cx| {
                v.oneiron.memory_open = true;
                v.select(TabId::Memory, window, cx);
            });
            let expanded = layout(window, cx);
            let child = expanded.slots[index(PROFILE_TABS, TabId::Memory)];
            assert_eq!(child.size, gpui::size(px(60.), px(TOPBAR_HEIGHT)));
            let light = tabs.read(cx).shared.borrow().lights[0];
            let pion_raytrace_lab::ui_material::UiLightShape::UpwardSegment { end, .. } = light.shape else { panic!() };
            assert!((light.center[0] - child.left().as_f32() - 13.5).abs() < 0.1);
            assert!((end[0] - child.right().as_f32() + 13.5).abs() < 0.1);
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn branch_children_click_once_and_hold_to_split_without_reordering() {
    use gpui::PlatformInput;
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let dock = DockHandle::default();
        dock.use_profile();
        dock.measure(Bounds::new(point(px(0.), px(91.)), gpui::size(px(1800.), px(800.))));
        dock.enabled(true);
        let selection = dock.clone();
        let clicks = Rc::new(RefCell::new(Vec::new()));
        let win = cx.open_window(gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(Bounds::new(
                point(px(0.), px(0.)), gpui::size(px(1800.), px(900.))))),
            ..Default::default()
        }, |window, cx| cx.new(|cx| {
            let mut bar = TopbarView::new(window, cx, TopbarState::default(), false, dock.clone(),
                Box::new(move |tab, _, _| selection.select(tab)), Box::new(|_, _, _| unreachable!()));
            bar.headless_presented = true;
            let log = clicks.clone();
            bar.set_oneiron_navigation(Rc::new(move |_, nav, _, _| log.borrow_mut().push(nav)), cx);
            bar.set_oneiron(true, false, false, cx);
            bar.oneiron.memory_open = true;
            bar.set_creation(true, Some(crate::creation::CreationPage::Video), cx);
            bar.advance(window, true, false, false, cx);
            bar
        })).unwrap();
        gpui::AnyWindowHandle::from(win).update(cx, |root, window, cx| {
            let bar = root.downcast::<TopbarView>().ok().unwrap();
            let down = |position| PlatformInput::MouseDown(MouseDownEvent {
                position, button: MouseButton::Left, click_count: 1, ..Default::default()
            });
            let up = |position| PlatformInput::MouseUp(MouseUpEvent {
                position, button: MouseButton::Left, click_count: 1, ..Default::default()
            });
            let drag = |position| PlatformInput::MouseMove(MouseMoveEvent {
                position, pressed_button: Some(MouseButton::Left), ..Default::default()
            });
            let edge = point(px(1750.), px(490.));
            for tab in [TabId::Memory, TabId::BotStatus].into_iter().chain(CREATION_LINKS[1..].iter().map(|&(p, _)| TabId::Creation(p))) {
                window.refresh();
                window.draw(cx).clear(cx);
                let view = bar.read(cx);
                let layout = view.measured.borrow().unwrap();
                let i = (0..layout.slots.len()).find(|&i| view.slot_tab(i) == tab).unwrap();
                let position = layout.slots[i].center() + point(px(0.), px(24.));
                assert_eq!(layout.hit(position), Some(i));
                window.dispatch_event(down(position), cx);
                window.dispatch_event(up(position), cx);
                assert_eq!(clicks.take(), [OneironNav::from(tab)]);
                window.dispatch_event(down(position), cx);
                bar.update(cx, |bar, _| bar.started -= HOLD);
                window.dispatch_event(drag(layout.slots[0].center()), cx);
                window.draw(cx).clear(cx);
                assert_eq!(bar.read(cx).display_order(PROFILE_TABS), PROFILE_TABS);
                window.dispatch_event(drag(edge), cx);
                assert!(dock.hint().is_some(), "{tab:?}");
                assert!(dock.take_commit().is_none());
                window.dispatch_event(up(edge), cx);
                assert!(dock.pane_visible(tab) && dock.pane_visible(TabId::Chat));
                assert_eq!(bar.read(cx).selected_tab(), tab);
                assert!(clicks.borrow().is_empty());
                let saved = dock.take_commit().unwrap();
                assert_eq!(crate::workspace_dock::DockLayout::from_json(&saved.to_json(None)), Some(saved));
                assert_eq!(dock.close_pane(1, tab), Some(TabId::Chat));
                bar.update(cx, |v, cx| v.select(TabId::Chat, window, cx));
                dock.take_commit();
            }
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn unified_bar_keeps_identity_and_layout_through_settings() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let shared = TopbarState::default();
        let win = cx.open_window(gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(Bounds::new(
                point(px(0.), px(0.)), gpui::size(px(680.), px(480.)),
            ))),
            ..Default::default()
        }, |window, cx| {
            let dock = DockHandle::default();
            dock.use_profile();
            cx.new(|cx| {
                let mut view = TopbarView::new(window, cx, shared.clone(), false, dock,
                    Box::new(|_, _, _| panic!("changed tab while switching routes")),
                    Box::new(|_, _, _| panic!("requested window close")));
                // The headless platform stays hidden; simulate a presented
                // input surface through the same production render path.
                view.headless_presented = true;
                view.set_oneiron(true, true, false, cx);
                view.set_oneiron_navigation(Rc::new(|_, _, _, _| panic!("layout activated a route")), cx);
                view.profile_order.swap(4, 5);
                view
            })
        }).unwrap();
        gpui::AnyWindowHandle::from(win).update(cx, |root, window, cx| {
            let tabs = root.downcast::<TopbarView>().ok().unwrap();
            let draw = |window: &mut Window, cx: &mut gpui::App| { window.refresh(); window.draw(cx).clear(cx); };
            let layout = |cx: &gpui::App| tabs.read(cx).measured.borrow().expect("all tab slots measured");
            let order = tabs.read(cx).profile_order;
            let settings_focus = tabs.read(cx).nav_focus[2].clone();
            window.focus(&settings_focus, cx);
            draw(window, cx);
            let scroll = tabs.read(cx).tab_scroll.clone();
            assert!(scroll.max_offset().x > px(24.));
            scroll.set_offset(point(px(-24.), px(0.)));
            draw(window, cx);
            let expected = layout(cx);
            let glass = shared.borrow().glass.expect("topbar prepaint");
            assert_eq!((glass.x, glass.y, glass.width, glass.height),
                (0., 0., f32::from(window.viewport_size().width), TOPBAR_HEIGHT));
            let position = expected.slots[1].center();
            assert_eq!(expected.hit(position), Some(1));

            for (home, bots, settings) in [
                (true, false, false), (false, false, true), (true, false, false),
                (false, true, false), (false, true, true), (false, true, false),
                (false, false, false), (false, false, true), (false, false, false),
            ] {
                tabs.update(cx, |view, cx| {
                    view.advance(window, true, false, settings, cx);
                    view.set_oneiron(true, home, bots, cx);
                });
                draw(window, cx);
                assert_eq!(shared.borrow().glass, Some(glass));
                assert!(layout(cx) == expected, "a route changed the measured tab slots");
                let view = tabs.read(cx);
                assert_eq!(view.tab_scroll.offset().x, px(-24.));
                assert!(view.hits_tab(position) && view.accepts_input(window));
                assert_eq!(view.profile_order, order);
                assert_eq!(view.selected_tab(), TabId::Chat);
                assert!(view.settings_button_focused(window));
                assert!(settings_focus.is_focused(window));
            }
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn real_topbar_button_and_key_packets_emit_one_navigation_each() {
    use crate::glass_window::{dispatch_topbar_shortcut, workspace_tab_bindings, workspace_tab_press};
    use gpui::{AnyWindowHandle, App, KeyUpEvent, Keystroke, PlatformInput};
    use std::cell::Cell;

    struct Host {
        bar: gpui::Entity<TopbarView>,
        terminal: FocusHandle,
        terminal_tabs: Rc<Cell<usize>>,
    }
    impl Render for Host {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let terminal_tabs = self.terminal_tabs.clone();
            div().size_full().flex().flex_col().key_context("PionGlassWorkspace PionGlassTabKeys")
                .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    let tab = workspace_tab_press(&event.keystroke, window);
                    let digit = event.keystroke.modifiers.control
                        && matches!(event.keystroke.key.as_bytes(), [b'1'..=b'9']);
                    if tab || digit {
                        let blocked = this.bar.read(cx).input_blocked;
                        dispatch_topbar_shortcut(&this.bar, event, tab, blocked, window, cx);
                    }
                }))
                .child(self.bar.clone())
                .child(div().track_focus(&self.terminal).key_context("PionTerminal")
                    .on_key_down(move |event, _, _| {
                        if event.keystroke.key == "tab" { terminal_tabs.set(terminal_tabs.get() + 1); }
                    }))
        }
    }

    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.bind_keys(workspace_tab_bindings());
        let calls = Rc::new(RefCell::new(Vec::new()));
        let terminal_tabs = Rc::new(Cell::new(0));
        let mut bar = None;
        let mut terminal = None;
        let win = cx.open_window(gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(Bounds::new(
                point(px(0.), px(0.)), gpui::size(px(680.), px(480.)),
            ))),
            ..Default::default()
        }, |window, cx| {
            let dock = DockHandle::default();
            dock.use_profile();
            let topbar = cx.new(|cx| {
                let mut view = TopbarView::new(window, cx, TopbarState::default(), false, dock,
                    Box::new(|_, _, _| {}), Box::new(|_, _, _| panic!("unexpected window close")));
                view.headless_presented = true;
                view.set_oneiron(true, false, false, cx);
                view.profile_order.swap(0, 1);
                let calls = calls.clone();
                view.set_oneiron_navigation(Rc::new(move |owner, nav, window, cx| {
                    let calls = calls.clone();
                    window.defer(cx, move |window, cx| {
                        calls.borrow_mut().push(nav);
                        owner.update(cx, |bar, cx| {
                            if let OneironNav::Tab(tab) = nav { bar.select(tab, window, cx); }
                            bar.advance(window, true, false, nav == OneironNav::Settings, cx);
                            bar.focus_navigation(nav, window, cx);
                        });
                    });
                }), cx);
                view
            });
            bar = Some(topbar.clone());
            let host = cx.new(|cx| {
                let focus = cx.focus_handle();
                terminal = Some(focus.clone());
                Host { bar: topbar, terminal: focus, terminal_tabs: terminal_tabs.clone() }
            });
            cx.new(|cx| gpui_base::Root::new(host, window, cx))
        }).unwrap();
        let bar = bar.unwrap();
        let terminal = terminal.unwrap();
        let win = AnyWindowHandle::from(win);
        let focus = |focus: &FocusHandle, cx: &mut App| win.update(cx, |_, window, cx| {
            window.focus(focus, cx);
            window.refresh();
            window.draw(cx).clear(cx);
        }).unwrap();
        let key = |name, is_held, cx: &mut App| win.update(cx, |_, window, cx| {
            let keystroke = Keystroke::parse_with_os(name, cx.platform_info().os).unwrap();
            let result = window.dispatch_event(PlatformInput::KeyDown(KeyDownEvent {
                keystroke: keystroke.clone(), is_held, prefer_character_input: false,
            }), cx);
            window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
            result.default_prevented
        }).unwrap();
        let assert_route = |expected: &[OneironNav], settings, tab, cx: &App| {
            let view = bar.read(cx);
            assert_eq!(&*calls.borrow(), expected);
            assert_eq!((view.settings, view.selected_tab()), (settings, tab));
        };
        focus(&bar.read(cx).focus[index(PROFILE_TABS, TabId::GitTree)].clone(), cx);
        assert!(key("right", false, cx));
        assert!(calls.borrow().is_empty());
        key("enter", false, cx); // Real Settings button activation.
        assert_route(&[OneironNav::Settings], true, TabId::Chat, cx);
        // Right-click the Agent link without activating it, then click Memory.
        win.update(cx, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let layout = bar.read(cx).measured.borrow().unwrap();
            assert!(layout.slots[2].is_empty());
            let position = point(layout.clip.unwrap().left() - px(30.), layout.slots[0].center().y);
            window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { position, button: MouseButton::Right, click_count: 1, ..Default::default() }), cx);
            window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { position, button: MouseButton::Right, click_count: 1, ..Default::default() }), cx);
            window.refresh();
            window.draw(cx).clear(cx);
            let layout = bar.read(cx).measured.borrow().unwrap();
            assert!(layout.slots[2].right() <= layout.slots[0].left());
            let child = layout.slots[2].intersect(&layout.clip.unwrap());
            assert_eq!(child.size, gpui::size(px(56.), px(TOPBAR_HEIGHT)));
            let position = child.center() + point(px(0.), px(22.));
            assert_eq!(layout.hit(position), Some(2));
            bar.update(cx, |v, cx| v.advance(window, false, false, true, cx));
            window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }), cx);
            window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { position, button: MouseButton::Left, click_count: 1, ..Default::default() }), cx);
            window.refresh();
            window.draw(cx).clear(cx);
            let first = bar.read(cx).shared.borrow().held_title.unwrap();
            bar.update(cx, |v, cx| { v.started -= HOLD / 2; cx.notify(); });
            window.draw(cx).clear(cx);
            let held = bar.read(cx).shared.borrow().held_title.unwrap();
            assert!(held.strength >= first.strength + 0.49 && held.strength < 1.);
            let [left, top, right, bottom] = held.bounds;
            assert!((top + bottom - 2. * position.y.as_f32()).abs() <= 1.);
            assert!(left > child.left().as_f32() && right < child.right().as_f32());
            window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { position, button: MouseButton::Left, click_count: 1, ..Default::default() }), cx);
        }).unwrap();
        use OneironNav::{Settings, Tab};
        use TabId::{GitTree, Memory};
        assert_route(&[Settings, Tab(Memory)], false, Memory, cx);
        focus(&bar.read(cx).nav_focus[2].clone(), cx);
        key("enter", false, cx);
        assert!(key("shift-tab", false, cx));
        assert_route(&[Settings, Tab(Memory), Settings, Tab(GitTree)], false, GitTree, cx);
        assert!(key("tab", false, cx));
        assert!(key("tab", true, cx));
        assert!(key("ctrl-1", false, cx));
        assert_route(&[Settings, Tab(Memory), Settings, Tab(GitTree), Tab(Memory), Tab(Memory)], false, Memory, cx);
        focus(&terminal, cx);
        key("tab", false, cx);
        key("shift-tab", false, cx);
        assert_eq!(terminal_tabs.get(), 2);
        assert_eq!(calls.borrow().len(), 6);
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn glass_uses_measured_bounds() {
    let glass = glass_layout([117.0, 0.0], [1163.0, TOPBAR_HEIGHT], [1280.0, 800.0]).unwrap();
    assert_eq!((glass.x, glass.y, glass.width, glass.height, glass.corner_radius), (117.0, 0.0, 1163.0, TOPBAR_HEIGHT, 0.0));
    assert!(glass_layout([0.0, 0.0], [0.0, TOPBAR_HEIGHT], [1280.0, 800.0]).is_none());
}
