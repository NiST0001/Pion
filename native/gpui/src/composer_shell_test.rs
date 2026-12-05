use super::*;
use gpui::{AnyWindowHandle, WindowBounds, WindowOptions, bounds, size};

struct Page(Entity<MainView>);
impl Render for Page {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The headless platform reports Hidden by design. Exercise the visible
        // page's actual layout; all input and animation gates retain their owners.
        let pane = self.0.read(cx).pane_height;
        let layout = self.0.update(cx, |main, cx| main.layout_page(true, window, cx));
        let top = TOPBAR_RESERVE + if pane.is_some() { 32. } else { 0. };
        div().size_full().flex().flex_col().child(div().h(px(top)).flex_none()).child(layout)
            .when_some(pane, |d, height| {
                d.child(div().h(px(window.viewport_size().height.as_f32() - top - height)).flex_none())
            })
    }
}

#[test]
fn oneiron_status_drawer_and_editor_share_one_measured_glass() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let slab = ComposerBounds::default();
        let attachment = AttachmentControl::default();
        let chat = ChatFrameState::default();
        let mut main = None;
        let win = cx.open_window(WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds(point(px(0.), px(0.)), size(px(1000.), px(680.))))),
            ..Default::default()
        }, |window, cx| {
            let view = cx.new(|cx| MainView::new(window, cx, slab.clone(), attachment.clone(), Picker::default(), false, chat.clone()));
            view.update(cx, |view, cx| {
                view.set_chat_context(false, "10:/demo/pion/demo/sessions/glass", CHAT_TAB, window, cx);
                view.set_oneiron(true, true, window, cx);
            });
            main = Some(view.clone());
            let root = cx.new(|_| Page(view));
            cx.new(|cx| gpui_base::Root::new(root, window, cx))
        }).unwrap();
        let main = main.unwrap();
        AnyWindowHandle::from(win).update(cx, |_, window, cx| {
            let view = main.read(cx);
            let measured = slab.borrow().expect("Oneiron shell geometry on slot 3000");
            assert_eq!(measured.corner_radius, 20.);
            assert_eq!(measured.bounds.size.height, view.editor_height.get() + px(HEADER_HEIGHT));
            assert!(attachment.borrow().geometry.is_none());
            let input = view.composer.read(cx).editor.input.clone();
            main.update(cx, |view, cx| {
                view.chat.advance_status(0., false, true, None);
                view.chat.toggle_detail();
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);
            let expanded = slab.borrow().expect("expanded unified shell");
            assert_eq!(expanded.corner_radius, 20.);
            assert_eq!(expanded.bounds.bottom(), measured.bounds.bottom());
            assert_eq!(expanded.bounds.top(), measured.bounds.top() - px(288.));
            assert!(chat.borrow().status_lights.is_empty());
            assert!(chat.borrow().glass.is_empty(), "no separate status slab on Home");
            main.update(cx, |view, cx| view.set_oneiron(true, false, window, cx));
            assert_eq!(main.read(cx).composer.read(cx).editor.input, input);
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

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
                editor.start_model_search(opening, &panel, gpui::ScrollHandle::new(), window, cx);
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
fn model_search_owns_the_first_escape_or_tab_after_ime_ends() {
    use crate::{backend_interactions::{InteractionPanel, MODEL_KEYS}, backend_models::{ModelSearch, ModelSearchKind}};
    use gpui::{KeyBinding, KeyDownEvent, Keystroke, NoAction, PlatformInput};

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
        cx.bind_keys(["escape", "tab", "shift-tab"].into_iter().flat_map(|key| {
            [MODEL_KEYS, "PionModelDrawer > Input"].map(|context| KeyBinding::new(key, NoAction, Some(context)))
        }));
        let fallback = Rc::new(Cell::new(0));
        let mut editor = None;
        let win = cx.open_window(WindowOptions::default(), |window, cx| {
            let main = cx.new(|cx| MainView::new(window, cx, Default::default(), Default::default(), Picker::default(), false, Default::default()));
            let composer = main.read(cx).composer.clone();
            let panel = cx.new(|cx| InteractionPanel::new(window, cx));
            main.update(cx, |main, cx| main.set_backend_panel(panel.clone(), cx));
            composer.update(cx, |composer, cx| composer.start_model_search(
                ModelSearch { opening: 1, kind: ModelSearchKind::Model }, &panel, gpui::ScrollHandle::new(), window, cx,
            ));
            editor = Some(composer.clone());
            let root = cx.new(|cx| SearchKeys { main, editor: composer, next: cx.focus_handle(), fallback: fallback.clone() });
            cx.new(|cx| gpui_base::Root::new(root, window, cx))
        }).unwrap();
        let editor = editor.unwrap();
        for key in ["escape", "tab", "shift-tab"] {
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
                    input.unmark_text(window, cx);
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
                assert!(dispatch(window, cx).default_prevented, "the next deliberate {key} is admitted");
            }).unwrap();
        }
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn oneiron_composer_overlays_history_and_the_tail_clears_it() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let slab = ComposerBounds::default();
        let chat = ChatFrameState::default();
        let mut main = None;
        let win = cx.open_window(WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds(point(px(0.), px(0.)), size(px(530.), px(410.))))),
            ..Default::default()
        }, |window, cx| {
            let view = cx.new(|cx| MainView::new(window, cx, slab.clone(), Default::default(), Picker::default(), false, chat.clone()));
            view.update(cx, |view, cx| {
                view.set_chat_context(false, "10:/demo/pion/demo/sessions/welcome", CHAT_TAB, window, cx);
                view.set_oneiron(true, false, window, cx);
            });
            main = Some(view.clone());
            let root = cx.new(|_| Page(view));
            cx.new(|cx| gpui_base::Root::new(root, window, cx))
        }).unwrap();
        let main = main.unwrap();
        AnyWindowHandle::from(win).update(cx, |_, window, cx| {
            let draw = |window: &mut Window, cx: &mut App| { window.refresh(); window.draw(cx).clear(cx); };
            let shell = slab.borrow().expect("floating glass").bounds;
            let scroll = main.update(cx, |view, _| view.chat.sample_history_scroll());
            assert_eq!(shell.bottom(), window.viewport_size().height - px(COMPOSER_BOTTOM_MARGIN));
            assert_eq!(scroll.bounds().bottom(), shell.bottom());
            let visible_ink_bottom = || chat.borrow().glass.iter().map(|p| (p.surface.y + p.surface.height).min(p.clip[3]))
                .reduce(f32::max).map(px).expect("visible transcript surfaces");
            assert!(visible_ink_bottom() > shell.top(), "messages remain laid out underneath the composer");
            let max = scroll.max_offset().y;
            assert!(max > px(0.));
            scroll.set_offset(point(px(0.), -max));
            draw(window, cx);
            assert_eq!(scroll.offset().y, -max);
            assert_eq!(slab.borrow().unwrap().bounds, shell);
            assert!(visible_ink_bottom() <= shell.top() - px(8.), "the last message can scroll fully above the composer");
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn main_view_shares_one_measured_glass_with_the_live_editor() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let shell = ComposerBounds::default();
        let attachment = AttachmentControl::default();
        let chat = ChatFrameState::default();
        let mut page = None;
        let win = cx.open_window(WindowOptions {
            // Leave room for visible message glass above the full drawer and multiline editor.
            window_bounds: Some(WindowBounds::Windowed(bounds(point(px(0.), px(0.)), size(px(2900.), px(840.))))),
            ..Default::default()
        }, |window, cx| {
            let main = cx.new(|cx| MainView::new(window, cx, shell.clone(), attachment.clone(), Picker::default(), false, chat.clone()));
            main.update(cx, |v, cx| v.set_chat_context(false, "10:/demo/pion/demo/sessions/glass", CHAT_TAB, window, cx));
            page = Some(main.clone());
            let root = cx.new(|_| Page(main));
            cx.new(|cx| gpui_base::Root::new(root, window, cx))
        }).unwrap();
        let page = page.unwrap();
        AnyWindowHandle::from(win).update(cx, |_, window, cx| {
            let composer = page.read(cx).composer.clone();
            let active = |cx: &App| composer.read(cx).editor.input.clone();
            let input = active(cx);
            let draw = |window: &mut Window, cx: &mut App| { window.refresh(); window.draw(cx).clear(cx); };
            let measured = || shell.borrow().expect("3000 measured in prepaint");
            let read = || measured().bounds;
            let a = read();
            assert_eq!(measured().corner_radius, a.size.height.as_f32() / 2.);
            assert_eq!(a.size.height, px(COMPOSER_MIN_HEIGHT + HEADER_HEIGHT));
            let proportional = px(1710.) * (a.size.height.as_f32() / 102.);
            assert!((a.size.width - proportional).abs() <= px(1.), "fit the width of the whole capsule");
            assert!((a.center().x - window.viewport_size().width * 0.5).abs() <= px(0.5));
            assert_eq!(a.bottom(), window.viewport_size().height - px(COMPOSER_BOTTOM_MARGIN));
            let before = attachment.borrow().geometry.unwrap().glass;
            page.update(cx, |v, cx| {
                v.chat.advance_status(0., false, true, None);
                v.chat.toggle_detail();
                cx.notify();
            });
            draw(window, cx);
            assert_eq!(read().bottom(), a.bottom());
            assert_eq!(read().top(), a.top() - px(288.));
            assert_eq!(attachment.borrow().geometry.unwrap().glass, before);

            const DRAFT: &str = "第一行\n第二行\n第三行\n第四行";
            input.update(cx, |editor, cx| editor.set_value(DRAFT, window, cx));
            draw(window, cx);
            draw(window, cx); // A changed editor height admits one rebudget, independently of the shell.
            let row = page.read(cx).editor_height.get();
            assert!(row > px(COMPOSER_MIN_HEIGHT));
            let opened = read();
            assert_eq!(opened.size.height, row + px(HEADER_HEIGHT + 288.));
            assert_eq!(measured().corner_radius, a.size.height.as_f32() / 2.);
            assert_eq!(opened.bottom(), a.bottom());
            // The 57 px slot can land on a half pixel beside a snapped row midpoint.
            let center = attachment.borrow().geometry.unwrap().glass.center().y;
            assert!((center - (a.bottom() - row * 0.5)).abs() <= px(0.5));
            let transcript = chat.borrow();
            assert!(!transcript.glass.is_empty());
            for patch in &transcript.glass {
                assert!((patch.surface.y + patch.surface.height).min(patch.clip[3]) <= opened.top().as_f32());
            }
            drop(transcript);

            const PANE_HEIGHT: f32 = 400.;
            page.update(cx, |main, cx| main.set_pane_height(Some(PANE_HEIGHT), cx));
            draw(window, cx);
            let pane_top = px(TOPBAR_RESERVE + 32.);
            let pane_budget = px(PANE_HEIGHT - COMPOSER_BOTTOM_MARGIN);
            let capped = read();
            assert!(opened.size.height > pane_budget);
            assert_eq!(page.read(cx).editor_height.get(), row);
            assert_eq!(capped.size.height, pane_budget, "drawer uses only the space above the intact editor and header");
            assert_eq!(capped.top(), pane_top);
            assert_eq!(capped.bottom(), pane_top + pane_budget);
            page.update(cx, |main, cx| main.set_pane_height(None, cx));
            draw(window, cx);
            assert_eq!(read(), opened, "restoring pane space restores the full drawer");

            let selection = input.read(cx).selected_range();
            for tab in ["记忆", CHAT_TAB, "状态", CHAT_TAB] {
                let hidden = tab != CHAT_TAB;
                page.update(cx, |v, cx| {
                    if hidden {
                        let press = point(px(40.), a.bottom() - px(51.));
                        v.composer.update(cx, |c, _| c.attachment_press = Some(press));
                        v.status_press = Some((v.chat_scope, StatusAction::Detail, press));
                    }
                    v.set_chat_context(false, "10:/demo/pion/demo/sessions/glass", tab, window, cx);
                    assert!(v.status_press.is_none() && v.composer.read(cx).attachment_press.is_none());
                });
                assert_eq!(input.read(cx).is_editable(), !hidden);
                if hidden {
                    assert!(shell.borrow().is_none(), "retire 3000 before layout");
                    assert!(attachment.borrow().geometry.is_none(), "retire 3001 before layout");
                    assert!(chat.borrow().status_lights.is_empty());
                    assert!(!input.read(cx).focus_handle(cx).is_focused(window));
                    assert!(page.read(cx).workspace_focus_available());
                    input.update(cx, |editor, cx| editor.replace_text_in_range(None, "隐藏输入", window, cx));
                }
                draw(window, cx);
                if hidden {
                    assert!(shell.borrow().is_none(), "hidden tab must not measure 3000");
                    assert!(attachment.borrow().geometry.is_none(), "hidden tab must not measure 3001");
                    assert!(chat.borrow().glass.is_empty());
                } else {
                    assert_eq!(read().size.height, opened.size.height, "restore the expanded drawer");
                    assert_eq!(read().bottom(), a.bottom());
                    assert!(attachment.borrow().geometry.is_some());
                }
                assert_eq!(active(cx), input);
                assert_eq!(input.read(cx).value().as_ref(), DRAFT);
                assert_eq!(input.read(cx).selected_range(), selection);
            }

            let route = |route: &str, window: &mut Window, cx: &mut App| {
                page.update(cx, |main, cx| main.set_chat_context(false, route, CHAT_TAB, window, cx));
            };
            route("10:/demo/pion/demo/sessions/motion", window, cx);
            assert_eq!(active(cx), input, "sample routes still share the original editor");
            for empty in ["", "local-draft:1"] {
                route(empty, window, cx);
                draw(window, cx);
                assert!(chat.borrow().glass.is_empty());
                assert!(active(cx).read(cx).is_editable());
            }
            let first = active(cx);
            assert!(first.read(cx).value().is_empty());
            assert!(!input.read(cx).is_editable());
            first.update(cx, |editor, cx| {
                editor.replace_text_in_range(None, "草稿一", window, cx);
                editor.select_all(window, cx);
            });
            let first_selection = first.read(cx).selected_range();
            composer.update(cx, |view, _| view.editor.saw_preedit = true);
            assert!(page.update(cx, |main, cx| main.navigation_blocked(window, cx, false)));

            // Adopt a host-supplied route even if it came from outside the UI's admission path.
            route("local-draft:2", window, cx);
            let second = active(cx);
            assert_ne!(first, second);
            assert!(second.read(cx).value().is_empty());
            assert!(!page.update(cx, |main, cx| main.navigation_blocked(window, cx, false)));
            second.update(cx, |editor, cx| editor.replace_text_in_range(None, "草稿二", window, cx));
            route("local-draft:1", window, cx);
            assert_eq!(page.read(cx).composer, composer);
            assert_eq!(active(cx), first);
            assert_eq!(first.read(cx).selected_range(), first_selection);
            assert!(page.update(cx, |main, cx| main.navigation_blocked(window, cx, true)));
            assert!(!page.update(cx, |main, cx| main.navigation_blocked(window, cx, true)));

            page.update(cx, |main, cx| main.set_pane_height(Some(141.), cx));
            draw(window, cx);
            assert_eq!(read().size.height, px(COMPOSER_MIN_HEIGHT + COMPACT_HEADER_HEIGHT));
            assert_eq!(read().bottom(), px(TOPBAR_RESERVE + 32. + 141. - 1.));
            assert_eq!(page.read(cx).editor_rows, 2);
            assert!(!page.read(cx).had_drawer_room);
            let focus = first.read(cx).focus_handle(cx);
            focus.focus(window, cx);
            draw(window, cx);
            let undo = cx.build_action("input::Undo", None).unwrap();
            focus.dispatch_action(undo.as_ref(), window, cx);
            assert!(first.read(cx).value().is_empty());
            assert_eq!(second.read(cx).value().as_ref(), "草稿二");
            assert_eq!(input.read(cx).value().as_ref(), DRAFT);

            page.update(cx, |main, cx| main.set_pane_height(Some(102.), cx));
            draw(window, cx);
            assert!(shell.borrow().is_none() && attachment.borrow().geometry.is_none());
            assert!(!first.read(cx).is_editable());
            page.update(cx, |main, cx| main.set_pane_height(None, cx));
            draw(window, cx);
            assert_eq!(read().bottom(), a.bottom());
            assert!(first.read(cx).is_editable());
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}
