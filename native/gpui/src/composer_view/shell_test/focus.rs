use super::*;

#[test]
fn settings_preedit_blocks_navigation_only_while_its_field_is_visible() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let mut main = None;
        let win = cx.open_window(WindowOptions::default(), |window, cx| {
            let view = cx.new(|cx| MainView::new(window, cx, Default::default(), Default::default(), Picker::default(), false, Default::default()));
            view.update(cx, |view, cx| { view.advance_page(true, "外观", None, window, true, false, cx); });
            main = Some(view.clone());
            let root = cx.new(|_| Page(view));
            cx.new(|cx| gpui_base::Root::new(root, window, cx))
        }).unwrap();
        let main = main.unwrap();
        AnyWindowHandle::from(win).update(cx, |_, window, cx| {
            let field = main.read(cx).wallpaper_editor.read(cx).test_visible_input();
            field.focus_handle(cx).focus(window, cx);
            field.update(cx, |input, cx| input.replace_and_mark_text_in_range(None, "海", None, window, cx));
            let blocked = |window: &mut Window, cx: &mut App| main.update(cx, |view, cx| view.navigation_blocked(window, cx, true));
            assert!(blocked(window, cx));
            field.update(cx, |input, cx| {
                assert!(input.marked_text_range(window, cx).is_some());
                input.unmark_text(window, cx);
            });
            assert!(!blocked(window, cx));

            field.update(cx, |input, cx| input.replace_and_mark_text_in_range(None, "晨", None, window, cx));
            assert!(blocked(window, cx));
            // Simulate an external section change before dispatch/presentation catches up.
            main.update(cx, |view, cx| { view.advance_page(true, "通用", None, window, true, false, cx); });
            assert!(!blocked(window, cx));
            assert!(field.update(cx, |input, cx| input.marked_text_range(window, cx).is_some()));
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn settings_exit_and_tab_switch_keep_focus_already_moved_to_topbar() {
    struct Workspace {
        topbar: FocusHandle,
        page: Entity<Page>,
    }
    impl Render for Workspace {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(Button::new("topbar-tab").track_focus(&self.topbar).child("Chat")).child(self.page.clone())
        }
    }

    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let mut workspace = None;
        let win = cx.open_window(WindowOptions::default(), |window, cx| {
            let main = cx.new(|cx| MainView::new(window, cx, Default::default(), Default::default(), Picker::default(), false, Default::default()));
            let page = cx.new(|_| Page(main.clone()));
            let topbar = cx.focus_handle();
            workspace = Some((main, topbar.clone()));
            let root = cx.new(|_| Workspace { topbar, page });
            cx.new(|cx| gpui_base::Root::new(root, window, cx))
        }).unwrap();
        let (main, topbar) = workspace.unwrap();
        AnyWindowHandle::from(win).update(cx, |_, window, cx| {
            let input = main.read(cx).composer.read(cx).editor.input.clone();
            input.update(cx, |editor, cx| {
                editor.set_value("原稿", window, cx);
                editor.focus(window, cx);
            });
            main.update(cx, |view, cx| {
                view.advance_page(true, "通用", None, window, true, false, cx);
                assert!(view.restore_focus);
            });
            topbar.focus(window, cx);
            main.update(cx, |view, cx| {
                view.advance_page(false, "通用", None, window, true, false, cx);
                assert!(topbar.is_focused(window));
                view.set_chat_context(false, "", "记忆", window, cx);
                view.set_chat_context(false, "", CHAT_TAB, window, cx);
                assert!(!view.restore_focus);
            });
            assert!(topbar.is_focused(window));
            assert_eq!(main.read(cx).composer.read(cx).editor.input, input);
            assert_eq!(input.read(cx).value().as_ref(), "原稿");
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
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
            // Menus retire only the focus lamps. F12 pauses input; both keep
            // the existing face, and the next prepaint publishes it again.
            for blocked in [true, false] {
                main.update(cx, |view, cx| {
                    view.set_composer_corner_blocked(blocked, cx);
                    view.set_panel_open(blocked, window, cx);
                });
                assert_eq!(slab.borrow().expect("overlay keeps measured face").bounds, expanded.bounds);
                window.refresh();
                window.draw(cx).clear(cx);
                assert_eq!(slab.borrow().expect("overlay prepaint keeps face").bounds, expanded.bounds);
                assert_eq!(main.read(cx).composer.read(cx).editor.input, input);
            }
            main.update(cx, |view, cx| view.set_oneiron(true, false, window, cx));
            assert_eq!(main.read(cx).composer.read(cx).editor.input, input);
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}
