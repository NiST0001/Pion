use super::*;

#[test]
fn model_search_edits_never_change_the_original_composer_receipt_or_selection() {
    use crate::backend_models::{ModelSearch, ModelSearchKind};
    use serde_json::json;

    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let mut composer = None;
        let win = cx.open_window(WindowOptions::default(), |window, cx| {
            let editor = cx.new(|cx| ComposerView::new(window, cx, Default::default(), Picker::default(), false));
            composer = Some(editor.clone());
            cx.new(|cx| gpui_base::Root::new(editor, window, cx))
        }).unwrap();
        let editor = composer.unwrap();
        AnyWindowHandle::from(win).update(cx, |_, window, cx| {
            let panel = cx.new(|cx| crate::backend_interactions::InteractionPanel::new(window, cx));
            let draft = editor.read(cx).editor.input.clone();
            editor.update(cx, |editor, cx| {
                let media = DraftMedia::parse(
                    &json!([{"id":"attachment-0a0529ec-99dd-4049-a3ba-bba56991caa1", "name":"image.png", "mimeType":"image/png", "width":1, "height":1, "byteLength":16}]),
                    &json!([{"id":"reference-46e327cc-130d-4543-8a29-30ae440f32ac", "name":"notes.txt", "path":"notes.txt", "mimeType":"text/plain", "byteLength":16}]),
                ).unwrap();
                assert!(editor.editor.replace_draft("原稿 📝\n第二行", &media, &editor.revision_clock, window, cx));
                draft.update(cx, |draft, cx| draft.set_selected_range(7..11, cx));
                let receipt = editor.editor.receipt(cx);
                let selection = draft.read(cx).selected_range();
                let caret = draft.read(cx).cursor();
                let opening = ModelSearch { opening: 1, kind: ModelSearchKind::Model };
                panel.update(cx, |panel, cx| panel.set_model_search("mock-route", Some(opening), cx));
                editor.start_model_search(opening, &panel, true, window, cx);
                let search = editor.visible_input().clone();
                assert_ne!(search, draft);
                search.update(cx, |input, cx| input.replace_text_in_range(None, "/model demo/high", window, cx));
                assert_eq!(editor.editor.receipt(cx), receipt);
                assert!(editor.sender_action(cx).is_none());
                editor.finish_model_search(true, window, cx);
                assert_eq!(editor.visible_input(), &draft);
                assert_eq!(editor.editor.receipt(cx), receipt);
                assert_eq!((draft.read(cx).selected_range(), draft.read(cx).cursor()), (selection, caret));
            });
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn status_picker_buttons_keep_a_real_press_across_same_selection_metadata() {
    use crate::chat_view::{PickerButtonBounds, SessionControl, SessionControlRequest, SessionControls};
    use gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput};

    let requests = Rc::new(RefCell::new(Vec::new()));
    let received = requests.clone();
    with_backend_composer(move |main, window, cx| {
        const ROUTE: &str = "session:held-status";
        let initial = SessionControls { revision: 7, can_model: true, can_think: true, ..Default::default() };
        cx.subscribe(main, move |_, event: &SessionControlRequest, _| received.borrow_mut().push(event.clone())).detach();
        cx.set_global(PickerButtonBounds::default());
        main.update(cx, |main, cx| {
            main.set_chat_context(false, ROUTE, CHAT_TAB, window, cx);
            assert!(main.set_session_controls(ROUTE, initial.clone()));
            cx.notify();
        });
        let draw = |window: &mut Window, cx: &mut App| { window.refresh(); window.draw(cx).clear(cx); };
        draw(window, cx);
        let buttons = cx.global::<PickerButtonBounds>().0.get().unwrap();
        for index in 0..buttons.len() {
            let position = buttons[index].center();
            let down = || PlatformInput::MouseDown(MouseDownEvent { position, button: MouseButton::Left, click_count: 1, ..Default::default() });
            let up = || PlatformInput::MouseUp(MouseUpEvent { position, button: MouseButton::Left, click_count: 1, ..Default::default() });
            window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }), cx);
            window.dispatch_event(down(), cx);
            assert!(main.read(cx).status_press.is_some());
            let mut changed = initial.clone();
            changed.project = format!("Project metadata {index}");
            if index == 0 { changed.can_think = false; changed.thinking = "high".into(); }
            else { changed.can_model = false; changed.model = "other/model".into(); }
            main.update(cx, |main, cx| { assert!(main.set_session_controls(ROUTE, changed.clone())); cx.notify(); });
            draw(window, cx);
            assert_eq!(cx.global::<PickerButtonBounds>().0.get().unwrap(), buttons);
            window.dispatch_event(up(), cx);
            assert!(main.read(cx).status_press.is_none());

            window.dispatch_event(down(), cx);
            changed.can_model = false;
            changed.can_think = false;
            main.update(cx, |main, cx| {
                assert!(main.set_session_controls(ROUTE, changed));
                assert!(main.set_session_controls(ROUTE, initial.clone()));
                cx.notify();
            });
            draw(window, cx);
            window.dispatch_event(up(), cx);
        }
    });
    assert_eq!(requests.borrow().iter().map(|request| (request.route.as_str(), request.revision, request.control)).collect::<Vec<_>>(),
        [("session:held-status", 7, SessionControl::Model), ("session:held-status", 7, SessionControl::Thinking)]);
}

#[test]
fn status_model_first_click_uses_live_activation_without_repaint() {
    use crate::chat_view::{PickerButtonBounds, SessionControl, SessionControlRequest, SessionControls};
    use gpui::{MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput};

    let requests = Rc::new(RefCell::new(Vec::new()));
    let received = requests.clone();
    with_backend_composer(move |main, window, cx| {
        const ROUTE: &str = "session:reactivation";
        let controls = SessionControls { revision: 7, can_model: true, ..Default::default() };
        cx.subscribe(main, move |_, event: &SessionControlRequest, _| received.borrow_mut().push(event.clone())).detach();
        cx.set_global(PickerButtonBounds::default());
        main.update(cx, |view, cx| {
            view.headless_picker_input = Some(false);
            view.set_chat_context(false, ROUTE, CHAT_TAB, window, cx);
            assert!(view.set_session_controls(ROUTE, controls.clone()));
            cx.notify();
        });
        let draw = |window: &mut Window, cx: &mut App| {
            window.refresh();
            window.draw(cx).clear(cx);
            cx.global::<PickerButtonBounds>().0.take().unwrap()[0].center()
        };
        let position = draw(window, cx);
        let active = |value, cx: &mut App| main.update(cx, |view, _| view.headless_picker_input = Some(value));
        let down = || PlatformInput::MouseDown(MouseDownEvent { position, button: MouseButton::Left, click_count: 1, ..Default::default() });
        let up = |position| PlatformInput::MouseUp(MouseUpEvent { position, button: MouseButton::Left, click_count: 1, ..Default::default() });
        let click = |armed, window: &mut Window, cx: &mut App| {
            window.dispatch_event(down(), cx);
            assert_eq!(main.read(cx).status_press.is_some(), armed);
            window.dispatch_event(up(position), cx);
            assert!(main.read(cx).status_press.is_none());
            assert!(cx.global::<PickerButtonBounds>().0.get().is_none(), "still using the last drawn Button tree");
        };

        active(true, cx);
        click(true, window, cx);
        active(false, cx);
        click(false, window, cx);
        // A down while inactive cannot be redeemed by reactivation before up.
        window.dispatch_event(down(), cx);
        active(true, cx);
        window.dispatch_event(up(position), cx);
        // A press made while active must still check activity when released.
        window.dispatch_event(down(), cx);
        assert!(main.read(cx).status_press.is_some());
        active(false, cx);
        window.dispatch_event(up(position), cx);
        assert!(main.read(cx).status_press.is_none());

        active(true, cx);
        window.dispatch_event(down(), cx);
        assert!(main.read(cx).status_press.is_some());
        window.dispatch_event(up(point(px(0.), position.y)), cx);
        main.update(cx, |view, cx| view.set_panel_open(true, window, cx));
        click(false, window, cx);
        main.update(cx, |view, cx| {
            view.set_panel_open(false, window, cx);
            assert!(view.set_session_controls(ROUTE, SessionControls { can_model: false, ..controls.clone() }));
        });
        // This stale tree still has a listener, but its true capability was revoked.
        click(false, window, cx);
        active(false, cx);
        assert_eq!(draw(window, cx), position);
        active(true, cx);
        click(false, window, cx);

        active(false, cx);
        main.update(cx, |view, _| assert!(view.set_session_controls(ROUTE, controls.clone())));
        assert_eq!(draw(window, cx), position);
        main.update(cx, |view, cx| {
            view.set_chat_context(false, "session:other", CHAT_TAB, window, cx);
            view.set_chat_context(false, ROUTE, CHAT_TAB, window, cx);
            assert!(view.set_session_controls(ROUTE, controls));
        });
        active(true, cx);
        click(false, window, cx);
    });
    let requests = requests.borrow();
    assert_eq!(requests.len(), 1);
    assert_eq!((requests[0].route.as_str(), requests[0].revision, requests[0].control),
        ("session:reactivation", 7, SessionControl::Model));
}

#[test]
fn status_drawer_switches_all_four_pages_without_folding_or_sharing_scroll() {
    use crate::backend_interactions::{DrawerPage::*, InteractionPanel, QueueDetail, QueueRow, WorkspaceAction, WorkspaceControls, WorkspaceRequest};
    use crate::backend_models::{ModelAction, ModelSearch, ModelSearchKind};
    use crate::chat_view::{PickerButtonBounds, SessionControl, SessionControlRequest, SessionControls};
    use gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput};

    let emitted = Rc::new(RefCell::new(Vec::new()));
    let buttons = emitted.clone();
    let closes = Rc::new(Cell::new(0));
    let count = closes.clone();
    with_composer_options(WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds(point(px(0.), px(0.)), size(px(1200.), px(800.))))),
        ..Default::default()
    }, move |main, window, cx| {
        const ROUTE: &str = "session:status-pages";
        cx.set_global(PickerButtonBounds::default());
        let panel = cx.new(|cx| InteractionPanel::new(window, cx));
        cx.subscribe(main, move |_, request: &SessionControlRequest, _| buttons.borrow_mut().push(request.control)).detach();
        cx.subscribe(&panel, move |_, req: &WorkspaceRequest, _| {
            assert!(matches!(req.action, WorkspaceAction::Model(_, ModelAction::Close)));
            count.set(count.get() + 1);
        }).detach();
        main.update(cx, |view, cx| {
            view.set_chat_context(false, ROUTE, CHAT_TAB, window, cx);
            view.set_oneiron(true, false, window, cx);
            view.set_backend_panel(panel.clone(), cx);
            view.set_session_controls(ROUTE, SessionControls { revision: 1, can_model: true, can_think: true, ..Default::default() });
            view.set_backend_status(ROUTE, &"工具记录\n".repeat(40), true);
            view.chat.advance_status(0., false, true, None);
        });
        let composer = main.read(cx).composer.clone();
        let draft = composer.read(cx).editor.input.clone();
        draft.update(cx, |input, cx| {
            input.focus(window, cx);
            input.replace_text_in_range(None, "保留原稿", window, cx);
            input.set_selected_range(0..2, cx);
        });
        let receipt = composer.read(cx).editor.receipt(cx);
        let selection = draft.read(cx).selected_range();
        let draw = |now, window: &mut Window, cx: &mut App| {
            main.update(cx, |view, _| view.picker_frame = (now, false));
            window.refresh();
            window.draw(cx).clear(cx);
        };
        draw(0., window, cx);
        // Euler circuit of the twelve directed page switches, then fold on Queue.
        let mut previous = None;
        for (i, page) in [Model, Queue, Activity, Thinking, Queue, Model, Activity, Queue, Thinking,
            Activity, Model, Thinking, Model, Queue, Queue].into_iter().enumerate() {
            let [model, thinking] = cx.global::<PickerButtonBounds>().0.get().unwrap();
            let shell = main.read(cx).bounds.borrow().unwrap().bounds;
            let position = match page {
                Model => model.center(),
                Thinking => thinking.center(),
                Queue => point(thinking.right() + px(20.), thinking.center().y),
                Activity => point(shell.center().x, shell.top() + px(14.)),
            };
            let button = MouseButton::Left;
            window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }), cx);
            window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { position, button, click_count: 1, ..Default::default() }), cx);
            assert!(main.read(cx).status_press.is_some(), "{previous:?} → {page:?}");
            window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { position, button, click_count: 1, ..Default::default() }), cx);
            if previous == Some(page) {
                assert!(!main.read(cx).chat.persistent_detail_requested());
                break;
            }
            // Session controls emit an intent. Publish its matching workspace projection.
            if matches!(page, Model | Thinking) {
                main.update(cx, |view, cx| assert!(view.show_model_picker_page(ROUTE, cx)));
                let kind = if page == Model { ModelSearchKind::Model } else { ModelSearchKind::Thinking };
                panel.update(cx, |panel, cx| {
                    let opening = panel.model_search(ROUTE).filter(|old| old.kind == kind)
                        .unwrap_or(ModelSearch { opening: i as u64 + 1, kind });
                    panel.set_model_search(ROUTE, Some(opening), cx);
                    if i == 0 { panel.set_model_query(opening, "demo", cx); }
                    let action = |a| WorkspaceAction::Model(opening.opening, a);
                    panel.set_controls(Some(WorkspaceControls { revision: 1, auth_revision: 0, history_pending: false,
                        model_label: Some("选择".into()), model_actions_enabled: true, model_choices_enabled: true,
                        resume_label: None, auth_label: None, auth_text: None,
                        queue_detail: Some(QueueDetail { status: None, notice: None, rows: vec![
                            QueueRow { line: "队列消息".into(), ..Default::default() }; 20] }),
                        actions: std::iter::once((action(ModelAction::Close), "".into()))
                            .chain((0..40).map(|n| (action(ModelAction::Choose(n)), format!("Demo {n}").into()))).collect(),
                    }), cx);
                });
            }
            let now = i as f64;
            draw(now, window, cx);
            assert!(main.read(cx).chat.backend_drawer_open());
            assert_eq!(main.read(cx).chat.drawer_page(cx), Some(page));
            draw(now + 0.09, window, cx);
            if let Some(old) = previous {
                let x = panel.read(cx).picker_presentation.outgoing(page, old).expect("slide is in progress");
                assert!(x.abs() > 0. && x.abs() < 1.);
            }
            draw(now + 0.25, window, cx);
            let editor = composer.read(cx).visible_input().clone();
            assert_eq!(editor == draft, matches!(page, Queue | Activity));
            assert_eq!(composer.read(cx).editor.receipt(cx), receipt);
            assert_eq!(draft.read(cx).selected_range(), selection);
            if page == Model { assert_eq!(editor.read(cx).value().as_ref(), "demo"); }
            let scroll = main.update(cx, |view, _| view.chat.drawer_scroll(page));
            let y = match page { Model => -100., Thinking => 0., Queue => -60., Activity => -35. };
            if i < 4 {
                assert!(scroll.max_offset().y >= px(-y));
                scroll.set_offset(point(px(0.), px(y)));
                draw(now + 0.3, window, cx);
            }
            assert_eq!(scroll.offset().y, px(y), "retained {page:?} offset");
            previous = Some(page);
        }
    });
    use SessionControl::{Model as M, Thinking as T};
    assert_eq!(&*emitted.borrow(), &[M, T, M, T, M, T, M]);
    assert_eq!(closes.get(), 1);
}

#[test]
fn measured_multiline_draft_allows_immediate_picker_escape_and_drains_ime_on_resize() {
    use crate::{backend_interactions::{InteractionPanel, ModelLayouts, WorkspaceAction, WorkspaceControls, WorkspaceRequest},
        backend_models::{ModelAction, ModelSearch, ModelSearchKind}, chat_view::SessionControl};
    use gpui::{KeyDownEvent, Keystroke, PlatformInput};

    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.bind_keys(crate::glass_window::workspace_tab_bindings());
        cx.set_global(ModelLayouts::default());
        const ROUTE: &str = "session:picker-room";
        const PANE: f32 = 170.; // Oneiron search row and a clipped first card, without a full activity row.
        const TOO_SHORT: f32 = 144.; // The first card is fully outside the viewport.
        let requests = Rc::new(RefCell::new(Vec::new()));
        let mut main = None;
        let win = cx.open_window(WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds(point(px(0.), px(0.)), size(px(1000.), px(680.))))),
            ..Default::default()
        }, |window, cx| {
            let view = cx.new(|cx| MainView::new(window, cx, Default::default(), Default::default(), Picker::default(), false, Default::default()));
            let panel = cx.new(|cx| InteractionPanel::new(window, cx));
            let tally = requests.clone();
            cx.subscribe(&panel, move |_, req: &WorkspaceRequest, _| tally.borrow_mut().push((req.revision, req.action))).detach();
            view.update(cx, |view, cx| {
                view.headless_picker_input = Some(true);
                view.set_oneiron(true, false, window, cx);
                view.enable_backend_composer(window, cx);
                view.set_chat_context(false, ROUTE, CHAT_TAB, window, cx);
                view.set_backend_panel(panel, cx);
            });
            main = Some(view.clone());
            let root = cx.new(|_| Page(view));
            cx.new(|cx| gpui_base::Root::new(root, window, cx))
        }).unwrap();
        let main = main.unwrap();
        AnyWindowHandle::from(win).update(cx, |_, window, cx| {
            let composer = main.read(cx).composer.clone();
            let panel = main.read(cx).backend_panel.clone().unwrap();
            let draft = composer.read(cx).editor.input.clone();
            let opening = ModelSearch { opening: 1, kind: ModelSearchKind::Model };
            draft.update(cx, |input, cx| {
                input.focus(window, cx);
                input.replace_text_in_range(None, "第一行\n第二行\n第三行", window, cx);
                input.set_selected_range(0..3, cx);
            });
            let draw = |window: &mut Window, cx: &mut App| { window.refresh(); window.draw(cx).clear(cx); };
            draw(window, cx);
            let receipt = composer.read(cx).editor.receipt(cx);
            let range = draft.read(cx).selected_range();
            panel.update(cx, |panel, cx| {
                panel.set_model_search(ROUTE, Some(opening), cx);
                panel.set_controls(Some(WorkspaceControls { revision: 1, auth_revision: 0, history_pending: false,
                    model_label: Some("选择会话模型".into()), model_actions_enabled: true, model_choices_enabled: false,
                    resume_label: None, auth_label: None, auth_text: None, queue_detail: None,
                    actions: vec![(WorkspaceAction::Model(1, ModelAction::Close), "".into()),
                        (WorkspaceAction::Model(1, ModelAction::Choose(0)), "Sea Wind".into())],
                }), cx);
            });
            let escape = |window: &mut Window, cx: &mut App| window.dispatch_event(PlatformInput::KeyDown(KeyDownEvent {
                keystroke: Keystroke::parse_with_os("escape", cx.platform_info().os).unwrap(),
                is_held: false, prefer_character_input: false,
            }), cx);
            let scope = main.update(cx, |view, cx| {
                assert!(view.had_drawer_room);
                view.chat.advance_status(0., true, false, None);
                assert!(view.show_model_picker_page(ROUTE, cx));
                view.set_pane_height(Some(PANE), cx);
                view.chat_scope
            });
            draw(window, cx);
            main.update(cx, |view, cx| {
                let (_, search_height) = view.picker_row_height.get().expect("real search row prepaint");
                assert!(search_height < px(COMPOSER_MIN_HEIGHT));
                let (_, space) = view.status_space_with_picker(PANE, HEADER_HEIGHT, window, true);
                assert_eq!(space.detail, 0.);
                assert!(space.picker_detail > 0.);
                for control in [SessionControl::Model, SessionControl::Thinking] {
                    assert!(ChatView::status_action_fits(space, StatusAction::Session(control, 0)));
                }
                assert!(!ChatView::status_action_fits(space, StatusAction::Detail));
                assert!(!ChatView::status_action_fits(space, StatusAction::Records));
                assert!(!ChatView::picker_has_room(view.status_space_with_picker(TOO_SHORT, COMPACT_HEADER_HEIGHT, window, true).1));
                let (compact, space) = view.status_space_with_picker(155., HEADER_HEIGHT, window, true);
                assert_eq!(compact, COMPACT_HEADER_HEIGHT);
                assert!(ChatView::picker_has_room(space));
                assert!(view.had_drawer_room);
                assert_eq!(view.chat_scope, scope, "the old measured row must not retire the opening");

                assert_ne!(composer.read(cx).visible_input(), &draft);
                assert!(view.model_drawer_can_close(window, cx));
                assert!(!view.command_drawer_current(window, cx), "Escape may close before mutations are admitted");
            });
            let search = composer.read(cx).visible_input().clone();
            assert!(search.read(cx).focus_handle(cx).is_focused(window));
            search.update(cx, |input, cx| input.replace_text_in_range(None, "Sea Wind", window, cx));
            // Resume from deactivation before checking the separate temporary overlay gate.
            for (active, overlay) in [(false, false), (true, false), (true, true), (true, false)] {
                main.update(cx, |view, cx| {
                    view.headless_picker_input = Some(active);
                    view.set_panel_open(overlay, window, cx);
                    cx.notify();
                });
                draw(window, cx);
                let view = main.read(cx);
                assert!(view.model_search_current(cx));
                assert!(view.chat.backend_drawer_requested(false));
                assert_eq!(panel.read(cx).model_search(ROUTE), Some(opening));
                assert_eq!(view.model_drawer_can_close(window, cx), active && !overlay);
                assert_eq!(composer.read(cx).visible_input(), &search);
                assert_eq!(search.read(cx).value().as_ref(), "Sea Wind");
                assert_eq!(composer.read(cx).editor.receipt(cx), receipt);
                if !active {
                    assert!(!escape(window, cx).default_prevented);
                    window.blur(cx);
                } else {
                    assert!(window.focused(cx).is_none(), "the picker never requests focus on resume");
                }
            }
            search.update(cx, |input, cx| input.focus(window, cx));
            draw(window, cx);
            assert!(escape(window, cx).default_prevented);
            let assert_draft = |window: &Window, cx: &App| {
                assert!(!main.read(cx).chat.backend_drawer_requested(false));
                assert_eq!(panel.read(cx).model_search(ROUTE), Some(opening));
                assert_eq!(composer.read(cx).visible_input(), &draft);
                assert!(draft.read(cx).focus_handle(cx).is_focused(window));
                assert_eq!(composer.read(cx).editor.receipt(cx), receipt);
                assert_eq!(draft.read(cx).selected_range(), range);
            };
            assert_draft(window, cx);

            for short in [TOO_SHORT, 90.] {
                main.update(cx, |view, cx| {
                    assert!(view.show_model_picker_page(ROUTE, cx));
                });
                draw(window, cx);
                let search = composer.read(cx).visible_input().clone();
                assert_ne!(search, draft);
                main.update(cx, |view, _| { view.chat.advance_status(1., false, true, None); });
                cx.global::<ModelLayouts>().0.borrow_mut().clear();
                draw(window, cx);
                let aperture = main.update(cx, |view, _| view.chat.drawer_scroll(crate::backend_interactions::DrawerPage::Model).bounds());
                let layouts = cx.global::<ModelLayouts>().0.borrow();
                let card = layouts.iter().find(|(action, _)| *action == WorkspaceAction::Model(1, ModelAction::Choose(0)))
                    .expect("first card still has prepaint room in a short pane").1;
                let visible = card.intersect(&aperture);
                assert!(visible.size.height > px(0.) && visible.size.height < card.size.height);
                drop(layouts);
                search.update(cx, |input, cx| input.replace_and_mark_text_in_range(None, "海", None, window, cx));
                main.update(cx, |view, cx| view.set_pane_height(Some(short), cx));
                draw(window, cx);
                assert_eq!(composer.read(cx).visible_input(), &search);
                assert!(composer.read(cx).search_draining());
                assert!(!main.read(cx).model_drawer_can_close(window, cx));
                assert!(!main.read(cx).command_drawer_current(window, cx));
                assert!(search.read(cx).focus_handle(cx).is_focused(window));
                assert!(main.update(cx, |view, cx| view.backend_draft_has_preedit(window, cx)));
                if short > 90. {
                    search.update(cx, |input, cx| input.replace_text_in_range(None, "海风", window, cx));
                    assert_eq!(search.read(cx).value().as_ref(), "海风");
                } else {
                    let result = escape(window, cx);
                    assert!(!result.propagate && !result.default_prevented, "live mark owns Escape");
                    // The headless platform needs an explicit IME cancellation callback.
                    search.update(cx, |input, cx| {
                        assert!(input.marked_text_range(window, cx).is_some());
                        input.replace_text_in_range(None, "", window, cx);
                        assert!(input.marked_text_range(window, cx).is_none());
                    });
                    assert_eq!(composer.read(cx).editor.receipt(cx), receipt);
                }
                draw(window, cx);
                assert_eq!(composer.read(cx).visible_input(), &draft);
                main.update(cx, |view, cx| view.set_pane_height(Some(PANE), cx));
                draw(window, cx);
                assert_draft(window, cx);
            }
            let focus = draft.read(cx).focus_handle(cx);
            let undo = cx.build_action("input::Undo", None).unwrap();
            focus.dispatch_action(undo.as_ref(), window, cx);
            assert!(draft.read(cx).value().is_empty());
        }).unwrap();
        assert_eq!(&*requests.borrow(), &[(1, WorkspaceAction::Model(1, ModelAction::Close))],
            "only explicit Escape emits a display close");
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn temporary_panel_close_preserves_focus_still_owned_by_the_workspace() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.open_window(WindowOptions::default(), |window, cx| {
            let main = cx.new(|cx| MainView::new(window, cx, Default::default(), Default::default(), Picker::default(), false, Default::default()));
            let navigation = cx.focus_handle();
            navigation.focus(window, cx);
            for panel_open in [true, false] {
                main.update(cx, |view, cx| { view.advance_page(false, "", None, window, true, panel_open, cx); });
                assert!(navigation.is_focused(window), "only the real panel owner retires panel focus");
            }
            let root = cx.new(|_| Page(main));
            cx.new(|cx| gpui_base::Root::new(root, window, cx))
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn pending_thinking_projection_keeps_the_drawer_and_parked_draft_through_blur_and_modal() {
    use crate::{backend_interactions::{InteractionPanel, WorkspaceAction, WorkspaceControls},
        backend_models::{ModelAction, ModelSearch, ModelSearchKind, ThinkingScale}};

    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        const ROUTE: &str = "session:pending-thinking";
        const OPENING: ModelSearch = ModelSearch { opening: 7, kind: ModelSearchKind::Thinking };
        let mut main = None;
        let slab = ComposerBounds::default();
        let win = cx.open_window(WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds(point(px(0.), px(0.)), size(px(1000.), px(680.))))),
            ..Default::default()
        }, |window, cx| {
            let view = cx.new(|cx| MainView::new(window, cx, slab.clone(), Default::default(), Picker::default(), false, Default::default()));
            let panel = cx.new(|cx| InteractionPanel::new(window, cx));
            view.update(cx, |view, cx| {
                view.headless_picker_input = Some(true);
                view.enable_backend_composer(window, cx);
                view.set_chat_context(false, ROUTE, CHAT_TAB, window, cx);
                view.set_backend_panel(panel, cx);
            });
            main = Some(view.clone());
            let root = cx.new(|_| Page(view));
            cx.new(|cx| gpui_base::Root::new(root, window, cx))
        }).unwrap();
        let main = main.unwrap();
        AnyWindowHandle::from(win).update(cx, |_, window, cx| {
            let composer = main.read(cx).composer.clone();
            let panel = main.read(cx).backend_panel.clone().unwrap();
            let draft = composer.read(cx).editor.input.clone();
            draft.update(cx, |input, cx| {
                input.focus(window, cx);
                input.replace_text_in_range(None, "停驻原稿\n第二行\n第三行", window, cx);
                input.set_selected_range(0..3, cx);
            });
            let draw = |window: &mut Window, cx: &mut App| { window.refresh(); window.draw(cx).clear(cx); };
            draw(window, cx);
            let receipt = composer.read(cx).editor.receipt(cx);
            let range = draft.read(cx).selected_range();
            let publish = |current, desired, cx: &mut App| panel.update(cx, |panel, cx| {
                panel.set_model_search(ROUTE, Some(OPENING), cx);
                panel.set_controls(Some(WorkspaceControls { revision: 3, auth_revision: 0, history_pending: false,
                    model_label: Some("选择思考等级".into()), model_actions_enabled: true, model_choices_enabled: true,
                    resume_label: None, auth_label: None, auth_text: None, queue_detail: None,
                    actions: vec![(WorkspaceAction::Model(7, ModelAction::Close), "".into()),
                        (WorkspaceAction::Model(7, ModelAction::Choose(1)), "high".into())],
                }), cx);
                panel.set_thinking_scale(Some(ThinkingScale { token: 7, snapshot: "runtime".into(),
                    levels: vec![(0, "off".into()), (1, "high".into())], current, desired, confirmed: None }), cx);
            });
            publish(Some(0), None, cx);
            main.update(cx, |view, cx| {
                view.chat.advance_status(0., false, true, None);
                assert!(view.show_model_picker_page(ROUTE, cx));
            });
            draw(window, cx);
            let search = composer.read(cx).visible_input().clone();
            assert_ne!(search, draft);
            assert!(search.read(cx).focus_handle(cx).is_focused(window));
            let expanded = slab.borrow().expect("expanded shell").bounds;
            let assert_parked = |cx: &App| {
                let view = main.read(cx);
                assert!(view.chat.backend_drawer_open() && view.chat.command_drawer_present(cx));
                assert_eq!(panel.read(cx).model_search(ROUTE), Some(OPENING));
                assert!(view.model_search_current(cx));
                assert_eq!(composer.read(cx).visible_input(), &search);
                assert_eq!(composer.read(cx).editor.receipt(cx), receipt);
                assert_eq!(draft.read(cx).selected_range(), range);
                assert_eq!(slab.borrow().expect("same expanded shell").bounds, expanded);
            };

            // The in-flight projection stays open and interactive until deactivation.
            publish(Some(0), Some(1), cx);
            draw(window, cx);
            assert_parked(cx);
            assert!(main.read(cx).command_drawer_current(window, cx));
            main.update(cx, |view, cx| { view.headless_picker_input = Some(false); cx.notify(); });
            window.blur(cx);
            draw(window, cx);
            assert_parked(cx);
            assert!(!main.read(cx).command_drawer_current(window, cx));
            publish(Some(1), None, cx);
            draw(window, cx);
            assert_parked(cx);

            main.update(cx, |view, cx| { view.headless_picker_input = Some(true); cx.notify(); });
            draw(window, cx);
            assert_parked(cx);
            assert!(main.read(cx).command_drawer_current(window, cx));
            assert!(window.focused(cx).is_none(), "reactivating the window never requests focus");

            search.update(cx, |input, cx| input.focus(window, cx));
            main.update(cx, |view, cx| view.set_panel_open(true, window, cx));
            window.blur(cx); // Focus leaves the search while the overlay owns input.
            draw(window, cx);
            assert_parked(cx);
            assert!(!main.read(cx).command_drawer_current(window, cx));
            main.update(cx, |view, cx| view.set_panel_open(false, window, cx));
            draw(window, cx);
            assert_parked(cx);
            assert!(main.read(cx).command_drawer_current(window, cx));
            assert!(window.focused(cx).is_none(), "resuming input never requests focus");

            panel.update(cx, |panel, cx| panel.set_model_search(ROUTE,
                Some(ModelSearch { kind: ModelSearchKind::Model, ..OPENING }), cx));
            draw(window, cx);
            let search = composer.read(cx).visible_input().clone();
            search.update(cx, |input, cx| {
                input.focus(window, cx);
                input.replace_and_mark_text_in_range(None, "海", None, window, cx);
                assert!(input.marked_text_range(window, cx).is_some());
            });
            // An exact command may withdraw the editable model search before its IME ends.
            panel.update(cx, |panel, cx| {
                panel.set_model_search(ROUTE, None, cx);
                panel.set_controls(None, cx);
            });
            draw(window, cx);
            assert!(composer.read(cx).search_draining());
            assert_eq!(composer.read(cx).visible_input(), &search);
            assert!(slab.borrow().expect("header and search remain").bounds.size.height < expanded.size.height,
                "the tool page stays hidden while the original search mark drains");
            assert_eq!(composer.read(cx).editor.receipt(cx), receipt);
            search.update(cx, |input, cx| input.unmark_text(window, cx));
            draw(window, cx);

            main.update(cx, |view, cx| view.set_chat_context(false, "session:other", CHAT_TAB, window, cx));
            draw(window, cx);
            assert!(!main.read(cx).model_search_current(cx));
            let view = composer.read(cx);
            assert_eq!(view.visible_input(), &view.editor.input);
            assert_ne!(view.visible_input(), &search);
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn model_search_keeps_ime_keys_local_and_admits_navigation_after_unmark() {
    use crate::{backend_interactions::InteractionPanel, backend_models::{ModelSearch, ModelSearchKind}};
    use gpui::{KeyDownEvent, Keystroke, PlatformInput};

    struct SearchKeys {
        main: Entity<MainView>,
        editor: Entity<ComposerView>,
        next: FocusHandle,
        fallback: Rc<Cell<usize>>,
    }
    impl Render for SearchKeys {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.editor.clone())
                .child(Button::new("after-search").track_focus(&self.next).child("Next"))
                .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    // Headless reports Hidden; exercise the admitted search surface and the
                    // same raw capture/fallthrough order as the workspace.
                    let handled = this.main.update(cx, |main, cx| main.model_search_surface_key(event, window, cx));
                    if !handled && !this.main.update(cx, |main, cx| main.navigation_blocked(window, cx, true)) {
                        this.fallback.set(this.fallback.get() + 1);
                    }
                }))
        }
    }

    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.bind_keys(crate::glass_window::workspace_tab_bindings());
        let fallback = Rc::new(Cell::new(0));
        let mut editor = None;
        let win = cx.open_window(WindowOptions::default(), |window, cx| {
            let main = cx.new(|cx| MainView::new(window, cx, Default::default(), Default::default(), Picker::default(), false, Default::default()));
            let composer = main.read(cx).composer.clone();
            let panel = cx.new(|cx| InteractionPanel::new(window, cx));
            main.update(cx, |main, cx| main.set_backend_panel(panel.clone(), cx));
            composer.update(cx, |composer, cx| composer.start_model_search(
                ModelSearch { opening: 1, kind: ModelSearchKind::Model }, &panel, true, window, cx,
            ));
            editor = Some(composer.clone());
            let root = cx.new(|cx| SearchKeys { main, editor: composer, next: cx.focus_handle(), fallback: fallback.clone() });
            cx.new(|cx| gpui_base::Root::new(root, window, cx))
        }).unwrap();
        let editor = editor.unwrap();
        for key in ["escape", "tab", "shift-tab", "up", "down", "left", "right", "enter"] {
            AnyWindowHandle::from(win).update(cx, |_, window, cx| {
                let input = editor.read(cx).visible_input().clone();
                input.update(cx, |input, cx| {
                    input.focus(window, cx);
                    input.replace_and_mark_text_in_range(None, "海", None, window, cx);
                });
            }).unwrap();
            AnyWindowHandle::from(win).update(cx, |_, window, cx| {
                let input = editor.read(cx).visible_input().clone();
                input.update(cx, |input, cx| {
                    assert!(input.marked_text_range(window, cx).is_some());
                });
                window.refresh();
                window.draw(cx).clear(cx);
                let dispatch = |window: &mut Window, cx: &mut App| window.dispatch_event(PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: Keystroke::parse_with_os(key, cx.platform_info().os).unwrap(),
                    is_held: false,
                    prefer_character_input: false,
                }), cx);
                let blocked = dispatch(window, cx);
                assert!(!blocked.propagate && !blocked.default_prevented, "{key}");
                assert_eq!(fallback.get(), 0, "{key} must not reach workspace navigation");
                assert!(input.read(cx).focus_handle(cx).is_focused(window));
                input.update(cx, |input, cx| input.unmark_text(window, cx));
                window.refresh();
                window.draw(cx).clear(cx);
                assert!(dispatch(window, cx).default_prevented, "the first {key} after unmark is admitted");
                assert_eq!(fallback.get(), 0);
            }).unwrap();
        }
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}
