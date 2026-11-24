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
fn main_view_shares_one_measured_glass_with_the_live_editor() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let shell = ComposerBounds::default();
        let attachment = AttachmentControl::default();
        let chat = ChatFrameState::default();
        let mut page = None;
        let win = cx.open_window(WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds(point(px(0.), px(0.)), size(px(2900.), px(676.))))),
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
            assert_eq!(read().top(), a.top() - px(192.));
            assert_eq!(attachment.borrow().geometry.unwrap().glass, before);

            const DRAFT: &str = "第一行\n第二行\n第三行\n第四行";
            input.update(cx, |editor, cx| editor.set_value(DRAFT, window, cx));
            draw(window, cx);
            draw(window, cx); // A changed editor height admits one rebudget, independently of the shell.
            let row = page.read(cx).editor_height.get();
            assert!(row > px(COMPOSER_MIN_HEIGHT));
            let opened = read();
            assert_eq!(opened.size.height, row + px(HEADER_HEIGHT + 192.));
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
