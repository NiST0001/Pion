use super::*;

#[test]
fn request_stack_floats_over_real_history_and_leaves_the_editor_in_place() {
    use crate::backend_interactions::InteractionPanel;
    use serde_json::json;
    with_composer_page(WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds(point(px(0.), px(0.)), size(px(1150.), px(800.))))),
        ..Default::default()
    }, false, |main, window, cx| {
        let layers = content_glass::Frame::default();
        cx.set_global(RequestLayers(layers.clone()));
        let panel = cx.new(|cx| InteractionPanel::new(window, cx));
        main.update(cx, |view, cx| {
            view.set_chat_context(false, "10:/demo/pion/demo/sessions/welcome", CHAT_TAB, window, cx);
            view.set_oneiron(true, false, window, cx);
            view.set_backend_panel(panel.clone(), cx);
        });
        let draw = |window: &mut Window, cx: &mut App| { window.refresh(); window.draw(cx).clear(cx); };
        draw(window, cx);
        let bounds = main.read(cx).bounds.clone();
        let face = main.read(cx).requests.face.clone();
        let editor = bounds.borrow().unwrap().bounds;
        let first = json!({"id":"p","cwd":"/demo","sessionPath":"/demo/chat",
            "toolName":"read","summary":"读取文件","detail":"src/lib.rs"});
        let second = json!({"id":"a","cwd":"/demo","sessionPath":"/demo/chat","toolName":"bash","detail":"pwd\n".repeat(40)});
        panel.update(cx, |p, cx| {
            p.set_scope("/demo".into(), Some("/demo/chat".into()), 1, 1, true, cx);
            p.update_permissions(1, &json!([first]), cx);
        });
        draw(window, cx);
        let stack = face.get().expect("only the first request is laid out").surface;
        assert_eq!(stack.width, oneiron::REQUEST_WIDTH);
        assert!(stack.height > 100. && stack.height < 300., "{stack:?}");
        assert_eq!(px(stack.y + stack.height), editor.top() - px(8.));
        assert_eq!(bounds.borrow().unwrap().bounds, editor);
        let scroll = main.update(cx, |view, _| view.chat.sample_history_scroll());
        assert_eq!(scroll.bounds().bottom(), editor.bottom());
        let chat = main.read(cx).chat_frame.clone();
        assert!(chat.borrow().glass.iter().any(|row| row.surface.y < stack.y + stack.height
            && row.surface.y + row.surface.height > stack.y), "message ink remains behind the requests");
        let first_scroll = panel.read(cx).external_scroll_id(window).unwrap();
        panel.update(cx, |p, cx| {
            p.update_permissions(1, &json!([first, second]), cx);
            p.update_questions(1, &json!([{"id":"q","cwd":"/demo","sessionPath":"/demo/chat",
                "method":"select","title":"AI 提问","message":"选择一个方案",
                "options":["较长的选项内容".repeat(12),"乙","丙","丁","戊","己","庚","辛","自定义回答…"]}]), cx);
        });
        draw(window, cx);
        assert_eq!(face.get().unwrap().surface.height, stack.height);
        assert_eq!(panel.read(cx).external_scroll_id(window).unwrap(), first_scroll);
        panel.update(cx, |p, cx| p.update_permissions(1, &json!([second]), cx));
        draw(window, cx);
        let second_scroll = panel.read(cx).external_scroll_id(window).unwrap();
        assert_ne!(second_scroll, first_scroll);
        assert!(face.get().unwrap().surface.height > stack.height);
        panel.update(cx, |p, cx| p.update_permissions(1, &json!([]), cx));
        draw(window, cx);
        let next = face.get().expect("question follows permission").surface;
        assert!(next.height > stack.height && next.height <= 460.);
        assert_ne!(panel.read(cx).external_scroll_id(window).unwrap(), second_scroll);
        let viewport = content_glass::visible_bounds(face.get().unwrap()).unwrap();
        let controls = || {
            let rows: Vec<_> = layers.borrow().surfaces.iter()
                .filter(|(_, level)| *level == content_glass::SurfaceLevel::RequestRaised)
                .filter_map(|(face, _)| content_glass::visible_bounds(*face)).collect();
            assert!(!rows.is_empty());
            for row in &rows { assert_eq!(row.intersect(&viewport), *row, "{row:?} exceeds {viewport:?}"); }
            rows
        };
        let before = controls();
        assert_eq!(viewport.bottom(), editor.top() - px(8.));
        let history = scroll.offset();
        window.dispatch_event(gpui::PlatformInput::Scroll(gpui::ScrollEvent {
            position: viewport.center(), delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-1200.))), ..Default::default()
        }), cx);
        draw(window, cx);
        let after = controls();
        assert_ne!(after, before, "long questions scroll within the panel");
        let [.., submit, cancel] = after.as_slice() else { panic!("missing question actions") };
        assert_eq!(submit.top(), cancel.top());
        assert!(submit.right() < cancel.left() && cancel.bottom() < viewport.bottom());
        assert_eq!(scroll.offset(), history);
        assert_eq!(bounds.borrow().unwrap().bounds, editor);
        panel.update(cx, |p, cx| p.set_scope("/other".into(), Some("/other/chat".into()), 1, 2, true, cx));
        draw(window, cx);
        assert!(face.get().is_none());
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
                    assert!(!page.read(cx).workspace_focus_available(), "hidden editor releases workspace focus");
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
            assert!(!page.update(cx, |main, cx| main.navigation_blocked(window, cx, false)), "stale flag without a live IME mark");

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
