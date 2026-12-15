use super::*;
use gpui::{AnyWindowHandle, FocusHandle, WindowBounds, WindowOptions, bounds, size};

use crate::controls::content_glass;

struct RequestLayers(content_glass::Frame);
impl gpui::Global for RequestLayers {}

struct Page(Entity<MainView>);
impl Render for Page {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The headless platform reports Hidden by design. Exercise the visible
        // page's actual layout; all input and animation gates retain their owners.
        let pane = self.0.read(cx).pane_height;
        let layout = self.0.update(cx, |main, cx| main.layout_page(true, window, cx));
        let layout = match cx.try_global::<RequestLayers>() {
            Some(layers) => content_glass::collect(layout, layers.0.clone(), true).into_any_element(),
            None => layout.into_any_element(),
        };
        let top = TOPBAR_RESERVE + if pane.is_some() { 32. } else { 0. };
        div().size_full().flex().flex_col().child(div().h(px(top)).flex_none()).child(layout)
            .when_some(pane, |d, height| {
                d.child(div().h(px(window.viewport_size().height.as_f32() - top - height)).flex_none())
            })
            .when(self.0.read(cx).headless_picker_input.is_some(), |page| page.capture_key_down(cx.listener(
                |this, event: &gpui::KeyDownEvent, window, cx| {
                    this.0.update(cx, |main, cx| main.model_search_key(event, window, cx));
                }
            )))
    }
}

#[path = "composer_history_navigation_test.rs"]
mod history_navigation_test;

#[test]
fn partially_clipped_composer_slide_keeps_the_full_contour_until_fully_hidden() {
    struct ClippedComposer {
        face: ComposerBounds,
        attachment: AttachmentControl,
        progress: f32,
    }
    impl Render for ClippedComposer {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let face = self.face.clone();
            let child = div().relative().w(px(200.)).h(px(120.)).flex_none()
                .child(canvas(move |measured, window, _| {
                    *face.borrow_mut() = ComposerShape::new(38.).measure(measured)
                        .clipped(window.content_mask().bounds,
                            Bounds::new(point(px(0.), px(0.)), window.viewport_size()));
                }, |_, _, _, _| {}).absolute().inset_0().size_full());
            div().w(px(150.)).h(px(80.)).overflow_hidden().child(ComposerSlide {
                child: child.into_any_element(), progress: self.progress,
                pane_glass: Some((self.face.clone(), self.attachment.clone())), completing: false,
                bounds: self.face.clone(), corner: None,
            })
        }
    }
    gpui_platform::headless().run(|cx| {
        let face: ComposerBounds = Default::default();
        let captured = face.clone();
        let mut root = None;
        let win = cx.open_window(WindowOptions::default(), |_, cx| {
            let view = cx.new(|_| ClippedComposer { face, attachment: Default::default(), progress: 0. });
            root = Some(view.clone());
            view
        }).unwrap();
        let root = root.unwrap();
        AnyWindowHandle::from(win).update(cx, |_, window, cx| {
            window.draw(cx).clear(cx);
            let initial = captured.borrow().expect("partial pane keeps the face");
            assert_eq!(initial.bounds.size, size(px(200.), px(120.)));
            assert_eq!(initial.clip.size, size(px(150.), px(80.)));
            assert_eq!(initial.corner_radius, ComposerShape::new(38.).corner(200., 120.));
            root.update(cx, |view, cx| { view.progress = 0.5; cx.notify(); });
            window.draw(cx).clear(cx);
            let sliding = captured.borrow().expect("visible slide keeps the face");
            assert_eq!(sliding.bounds.size, initial.bounds.size);
            assert_eq!(sliding.bounds.top(), initial.bounds.top() + px(40.));
            assert_eq!(sliding.clip.size, size(px(150.), px(40.)));
            assert_eq!(sliding.corner_radius, initial.corner_radius);
            root.update(cx, |view, cx| { view.progress = 1.; cx.notify(); });
            window.draw(cx).clear(cx);
            assert!(captured.borrow().is_none(), "zero visible height retires the face");
            root.update(cx, |view, cx| { view.progress = 0.; cx.notify(); });
            window.draw(cx).clear(cx);
            assert_eq!(*captured.borrow(), Some(initial), "restored pane republishes its full contour");
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

fn with_backend_composer(test: impl FnOnce(&Entity<MainView>, &mut Window, &mut App) + 'static) {
    with_composer_options(WindowOptions::default(), test)
}

fn with_composer_options(options: WindowOptions, test: impl FnOnce(&Entity<MainView>, &mut Window, &mut App) + 'static) {
    with_composer_page(options, true, test);
}

fn with_composer_page(options: WindowOptions, backend: bool, test: impl FnOnce(&Entity<MainView>, &mut Window, &mut App) + 'static) {
    gpui_platform::headless().run(move |cx| {
        gpui_base::init(cx);
        let mut main = None;
        let win = cx.open_window(options, |window, cx| {
            let view = cx.new(|cx| MainView::new(window, cx, Default::default(), Default::default(), Picker::default(), false, Default::default()));
            view.update(cx, |view, cx| {
                view.headless_picker_input = Some(true);
                if backend { view.enable_backend_composer(window, cx); }
            });
            main = Some(view.clone());
            let root = cx.new(|_| Page(view));
            cx.new(|cx| gpui_base::Root::new(root, window, cx))
        }).unwrap();
        AnyWindowHandle::from(win).update(cx, |_, window, cx| test(&main.unwrap(), window, cx)).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn composer_grows_to_twenty_lines_and_respects_the_applied_limit() {
    with_composer_options(WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds(point(px(0.), px(0.)), size(px(1120.), px(1280.))))),
        ..Default::default()
    }, |main, window, cx| {
        main.update(cx, |view, cx| {
            view.set_oneiron(true, false, window, cx);
            view.set_chat_context(false, "long-draft", CHAT_TAB, window, cx);
        });
        let input = main.read(cx).composer.read(cx).editor.input.clone();
        let measure = |window: &mut Window, cx: &mut App| {
            for _ in 0..3 { window.refresh(); window.draw(cx).clear(cx); }
            main.read(cx).editor_height.get().as_f32()
        };
        let short = measure(window, cx);
        input.update(cx, |editor, cx| editor.set_value("line\n".repeat(24), window, cx));
        let tall = measure(window, cx);
        let line = input.read(cx).line_height().unwrap().as_f32();
        assert_eq!(main.read(cx).editor_rows, 20);
        assert!(tall >= 20. * line - 1., "{tall} for 20 × {line}");
        main.update(cx, |view, cx| view.set_row_limit(8, cx));
        let limited = measure(window, cx);
        assert!((tall - limited - 12. * line).abs() <= 1., "{tall} -> {limited}");
        input.update(cx, |editor, cx| editor.set_value("one", window, cx));
        assert_eq!(measure(window, cx), short);
    });
}

#[test]
fn draft_strip_inserts_existing_items_without_duplicating_media() {
    with_backend_composer(|main, window, cx| {
        let route = "draft-strip";
        let media = DraftMedia::parse(
            &serde_json::json!([{"id":"attachment-0a0529ec-99dd-4049-a3ba-bba56991caa1","name":"img.png","mimeType":"image/png","width":1,"height":1,"byteLength":16}]),
            &serde_json::json!([{"id":"reference-46e327cc-130d-4543-8a29-30ae440f32ac","name":"notes.txt","path":"notes.txt","mimeType":"text/plain","byteLength":16}]),
        ).unwrap();
        main.update(cx, |view, cx| {
            view.set_chat_context(false, route, CHAT_TAB, window, cx);
            view.set_backend_media_scope(Some(1), cx);
            let empty = view.backend_draft_receipt(route, cx).unwrap();
            assert!(view.media_strip(window, cx).is_none());
            assert!(view.replace_backend_media(route, &empty, &media, window, cx));
        });
        window.draw(cx).clear(cx);
        main.update(cx, |view, cx| {
            assert!(view.editor_height.get() >= px(COMPOSER_MIN_HEIGHT + media_strip::HEIGHT));
            let image = view.missing_thumbnail(cx).unwrap();
            assert_eq!(image, media.attachments[0].id);
            use crate::backend_media::{DraftPreview, MediaContext, MediaEvent};
            let selection = crate::backend_chat::Selection {
                route: route.into(), revision: 1,
                target: pion_native_dev::conversation_state::ConversationTarget::new_session("/work".into()),
            };
            let context = MediaContext { selection, draft: view.backend_draft_receipt(route, cx).unwrap() };
            view.adopt_thumbnail(MediaEvent::Preview { context, id: image.clone(),
                result: Ok(DraftPreview::Image(pion_native_dev::private_preview::MediaPreview {
                    width: 2, height: 2, rgba: vec![255; 16],
                })),
            }, cx);
            assert!(view.thumbnails[&image].is_some());
            assert_eq!(view.missing_thumbnail(cx), None);
        });
        window.draw(cx).clear(cx);
        main.update(cx, |view, cx| {
            for item in media.attachments.iter().chain(&media.references) {
                let draft = view.backend_draft_receipt(route, cx).unwrap();
                assert!(view.insert_backend_media_reference(route, &draft, &item.id, None, window, cx));
                assert!(!view.insert_backend_media_reference(route, &draft, &item.id, None, window, cx));
            }
            let draft = view.backend_draft_receipt(route, cx).unwrap();
            assert!(draft.text.contains("@\"图像 1\"") && draft.text.contains("@notes.txt"));
            assert_eq!(view.backend_media(route, cx), Some(media));
        });
    });
}

#[test]
fn tab_queues_editor_text_and_enter_still_steers_while_ime_keeps_tab() {
    use gpui::{KeyDownEvent, Keystroke, PlatformInput};
    let sends = Rc::new(std::cell::RefCell::new(Vec::new()));
    let events = sends.clone();
    with_backend_composer(move |main, window, cx| {
        cx.bind_keys(crate::glass_window::workspace_tab_bindings());
        let route = "session:queue";
        main.update(cx, |view, cx| {
            view.set_chat_context(false, route, CHAT_TAB, window, cx);
            view.set_backend_composer_admission(route, BackendComposerAdmission::StopAndSend, cx);
        });
        let composer = main.read(cx).composer.clone();
        composer.update(cx, |v, _| v.headless_sender = true);
        cx.subscribe(&composer, move |_, event: &BackendComposerEvent, _| {
            if let BackendComposerEvent::Send { queue, draft, .. } = event {
                events.borrow_mut().push((*queue, draft.text.clone()));
            }
        }).detach();
        let input = composer.read(cx).editor.input.clone();
        input.update(cx, |state, cx| {
            state.set_value("下一条", window, cx);
            state.focus(window, cx);
        });
        let press = |key, window: &mut Window, cx: &mut App| {
            window.refresh();
            window.draw(cx).clear(cx);
            window.dispatch_event(PlatformInput::KeyDown(KeyDownEvent {
                keystroke: Keystroke::parse_with_os(key, cx.platform_info().os).unwrap(),
                is_held: false, prefer_character_input: false,
            }), cx);
        };
        press("tab", window, cx);
        press("enter", window, cx);
        input.update(cx, |state, cx| state.replace_and_mark_text_in_range(None, "字", None, window, cx));
        press("tab", window, cx);
    });
    assert_eq!(*sends.borrow(), vec![(true, "下一条".to_owned()), (false, "下一条".to_owned())]);
}

#[test]
fn first_character_composition_and_commit_keep_the_same_oneiron_editor() {
    with_backend_composer(|main, window, cx| {
        let route = "session:ime";
        main.update(cx, |v, cx| {
            v.set_chat_context(false, route, CHAT_TAB, window, cx);
            v.set_oneiron(true, false, window, cx);
            v.set_backend_composer_admission(route, BackendComposerAdmission::StopAndSend, cx);
        });
        let composer = main.read(cx).composer.clone();
        let input = composer.read(cx).editor.input.clone();
        input.update(cx, |state, cx| {
            state.focus(window, cx);
            state.replace_and_mark_text_in_range(None, "zi", None, window, cx);
            assert!(state.marked_text_range(window, cx).is_some());
        });
        window.draw(cx).clear(cx);
        input.update(cx, |state, cx| {
            state.replace_text_in_range(None, "字", window, cx);
            assert!(state.marked_text_range(window, cx).is_none());
            assert_eq!(state.value().as_str(), "字");
        });
        window.draw(cx).clear(cx);
        assert_eq!(composer.read(cx).editor.input, input);
    });
}

#[test]
fn sidebar_child_uses_an_independent_transcript_and_parks_the_parent_editor() {
    use crate::child_sessions::ChildSessions;
    use crate::chat_view::{BackendHistory, BackendRow};
    use gpui::{KeyDownEvent, Keystroke, PlatformInput};
    use serde_json::json;
    with_backend_composer(|main, window, cx| {
        let draw = |window: &mut Window, cx: &mut App| {
            for _ in 0..3 { window.refresh(); window.draw(cx).clear(cx); }
        };
        let route = "session:/p/parent\0p";
        main.update(cx, |view, cx| {
            view.set_oneiron(true, false, window, cx);
            view.set_chat_context(false, route, CHAT_TAB, window, cx);
            view.set_backend_composer_admission(route, BackendComposerAdmission::StopAndSend, cx);
            let rows = (0..40).map(|i| BackendRow { render_key: Some(i + 1), sdk_id: Some(format!("parent-{i}")),
                latest_page: true, user: i % 2 == 0, text:"parent".into(), message_time:None, turn_time:None,
                turn_files:None, user_images:None, tool_group:None, reasoning_summary:None }).collect();
            view.set_backend_chat(route, rows, BackendHistory::Ready, String::new(), false, None);
            view.chat.present_history_layout_for_test();
        });
        let composer = main.read(cx).composer.clone();
        composer.update(cx, |view, _| view.headless_sender = true);
        cx.subscribe(&composer, |_, event: &BackendComposerEvent, _| {
            assert!(!matches!(event, BackendComposerEvent::Send { .. }), "read-only view submitted the parent draft");
        }).detach();
        let input = composer.read(cx).editor.input.clone();
        input.update(cx, |editor, cx| {
            editor.set_value("原稿", window, cx);
            editor.focus(window, cx);
            editor.set_selected_range(0..3, cx);
        });
        draw(window, cx);
        let parent = main.read(cx).chat.history_scroll_for_test().unwrap();
        parent.set_offset(point(px(0.), px(-64.)));
        draw(window, cx);
        let parked = parent.offset();
        assert!(parked.y < px(0.) && main.read(cx).bounds.borrow().is_some());
        let mut session = json!({"id":"child", "runtimeId":"r","backendId":"b","parentToolCallId":"t",
            "parentSessionPath":"/p/parent","parentSessionId":"p","cwd":"/p","name":"检查","status":"running",
            "revision":1,"truncated":false,"rows":[
                {"id":"thinking","kind":"thinking","text":"正在分析"},
                {"id":"tool","kind":"tool","toolName":"read","state":"completed","text":"result"},
                {"id":"answer","kind":"assistant","text":"**result** [link](https://example.invalid/) ![image](bad)\n\n正文\n\n".repeat(30)}
            ]});
        let mut source = ChildSessions::fixture(json!([session]));
        for revision in [1, 2] {
            session["revision"] = json!(revision);
            if revision == 2 {
                session["status"] = json!("completed");
                session["rows"].as_array_mut().unwrap().push(json!({"id":"end","kind":"assistant","text":"结束"}));
            }
            source.show_fixture(session.clone());
            main.update(cx, |view, cx| {
                view.project_child(&source, window, cx);
                view.child.as_mut().unwrap().chat.present_history_layout_for_test();
            });
            draw(window, cx);
            let view = main.read(cx);
            assert!(view.bounds.borrow().is_none() && !view.chat_visible());
            assert!(composer.read(cx).blocked && !view.chat_frame.borrow().glass.is_empty());
            assert!(!input.read(cx).focus_handle(cx).is_focused(window));
            let scroll = view.child.as_ref().unwrap().chat.history_scroll_for_test().unwrap();
            for key in ["enter", "tab"] {
                window.dispatch_event(PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: Keystroke::parse_with_os(key, cx.platform_info().os).unwrap(),
                    is_held: false, prefer_character_input: false,
                }), cx);
            }
            assert!(scroll.max_offset().y > px(160.));
            if revision == 1 { scroll.set_offset(point(px(0.), px(-120.))); }
            assert_eq!(scroll.offset().y, px(-120.));
            assert_eq!(parent.offset(), parked);
        }
        source.select(None);
        main.update(cx, |view, cx| view.project_child(&source, window, cx));
        draw(window, cx);
        assert!(main.read(cx).bounds.borrow().is_some() && !composer.read(cx).blocked);
        assert_eq!(parent.offset(), parked);
        assert_eq!(composer.read(cx).editor.input, input);
        assert_eq!(input.read(cx).value().as_ref(), "原稿");
        assert_eq!(input.read(cx).selected_range(), 0..3);
    });
}

#[test]
fn input_history_restores_multiline_draft_in_the_original_editor() {
    with_backend_composer(|main, window, cx| {
        const ROUTE: &str = "session:history";
        main.update(cx, |view, cx| view.set_chat_context(false, ROUTE, CHAT_TAB, window, cx));
        let composer = main.read(cx).composer.clone();
        let input = composer.read(cx).editor.input.clone();
        let rows = [(1, "早一条"), (2, "最近一条")].map(|(key, text)| crate::chat_view::BackendRow {
            render_key: Some(key), user: true, text: text.into(), latest_page: true, sdk_id: None,
            message_time: None, turn_time: None, turn_files: None, user_images: None, tool_group: None, reasoning_summary: None,
        });
        let draft = "保留\n草稿";
        input.update(cx, |editor, cx| {
            editor.set_value(draft, window, cx);
            editor.set_selected_range(0..3, cx);
        });
        let step = |up, window: &mut Window, cx: &mut App| composer.update(cx, |v, cx| v.step_input_history(&rows, up, window, cx));
        assert!(!step(true, window, cx));
        input.update(cx, |editor, cx| editor.set_selected_range(0..0, cx));
        for (up, want) in [(true, "最近一条"), (true, "早一条"), (false, "最近一条"), (false, draft)] {
            assert!(step(up, window, cx));
            assert_eq!(input.read(cx).value().as_ref(), want);
            assert_eq!(input.read(cx).selected_range(), want.len()..want.len());
        }
        assert!(!step(false, window, cx));
        assert_eq!(input, composer.read(cx).editor.input);
    });
}

#[test]
fn composer_freeze_follows_its_editor_and_late_release_leaves_the_current_editor_alone() {
    with_backend_composer(|main, window, cx| {
        const A: &str = "session:a";
        const B: &str = "session:b";
        let composer = main.read(cx).composer.clone();
        let select = |route, window: &mut Window, cx: &mut App| {
            main.update(cx, |view, cx| view.set_chat_context(false, route, CHAT_TAB, window, cx));
            composer.read(cx).editor.input.clone()
        };
        let a = select(A, window, cx);
        let empty_a = main.read(cx).backend_draft_receipt(A, cx).unwrap();
        main.update(cx, |view, cx| view.set_backend_draft_frozen(true, cx));
        assert!(!a.read(cx).is_editable());

        let b = select(B, window, cx);
        assert_ne!(a, b);
        assert!(b.read(cx).is_editable());
        b.update(cx, |input, cx| {
            input.replace_text_in_range(None, "draft B", window, cx);
            input.set_selected_range(0..5, cx);
        });
        let draft_b = main.read(cx).backend_draft_receipt(B, cx).unwrap();
        // Even an independently frozen destination must survive A's release.
        main.update(cx, |view, cx| {
            view.set_backend_draft_frozen_for(B, b.entity_id(), true, cx);
            view.set_backend_draft_frozen_for(A, a.entity_id(), false, cx);
        });
        assert!(!b.read(cx).is_editable());
        assert!(!a.read(cx).is_editable(), "released A is still parked");
        assert_eq!(main.read(cx).backend_draft_receipt(B, cx), Some(draft_b));
        assert_eq!(b.read(cx).selected_range(), 0..5);

        assert_eq!(select(A, window, cx), a);
        assert!(a.read(cx).is_editable());
        main.update(cx, |view, cx| view.discard_backend_draft_editor(A, window, cx));
        assert_eq!(select(B, window, cx), b);
        assert!(!b.read(cx).is_editable(), "B kept its transaction while parked");
        let new_a = select(A, window, cx);
        assert_ne!(new_a, a);
        main.update(cx, |view, cx| {
            view.set_backend_draft_frozen(true, cx);
            view.set_backend_draft_frozen_for(A, a.entity_id(), false, cx);
            assert!(view.restore_backend_draft(A, &empty_a, "retired restore", &DraftMedia::default(), window, cx).is_none());
        });
        assert!(!new_a.read(cx).is_editable(), "old A cannot release a replacement at the same route");
        assert!(new_a.read(cx).value().is_empty());
    });
}

#[test]
fn composer_parked_ime_only_guards_its_own_draft() {
    with_backend_composer(|main, window, cx| {
        const A: &str = "session:marked";
        const B: &str = "session:other";
        let composer = main.read(cx).composer.clone();
        let select = |route, window: &mut Window, cx: &mut App| {
            main.update(cx, |view, cx| view.set_chat_context(false, route, CHAT_TAB, window, cx));
            composer.read(cx).editor.input.clone()
        };
        let a = select(A, window, cx);
        a.update(cx, |input, cx| {
            input.focus(window, cx);
            input.replace_and_mark_text_in_range(None, "海", None, window, cx);
        });
        main.update(cx, |view, cx| {
            assert!(view.backend_draft_has_preedit(window, cx));
            assert!(view.navigation_blocked(window, cx, true));
        });

        // A host selection can arrive without a UI navigation press.
        let b = select(B, window, cx);
        let empty_b = main.read(cx).backend_draft_receipt(B, cx).unwrap();
        main.update(cx, |view, cx| {
            assert!(view.completed_backend_draft_receipt(A, window, cx).is_none());
            assert!(!view.backend_draft_has_preedit(window, cx));
            assert!(!view.navigation_blocked(window, cx, true));
            assert!(view.restore_backend_draft(B, &empty_b, "restored B", &DraftMedia::default(), window, cx).is_some());
        });
        assert_eq!(b.read(cx).value().as_ref(), "restored B");

        assert_eq!(select(A, window, cx), a);
        assert!(main.update(cx, |view, cx| view.backend_draft_has_preedit(window, cx)));
        a.update(cx, |input, cx| input.replace_text_in_range(None, "海风", window, cx));
        let completed = main.update(cx, |view, cx| view.completed_backend_draft_receipt(A, window, cx)).unwrap();
        assert_eq!(completed.text, "海风");
    });
}

#[test]
fn composer_keeps_edits_made_while_draft_restore_and_history_are_pending() {
    with_backend_composer(|main, window, cx| {
        const ROUTE: &str = "session:loading";
        let composer = main.read(cx).composer.clone();
        let empty = main.update(cx, |view, cx| {
            view.set_chat_context(false, "session:previous", CHAT_TAB, window, cx);
            let previous = composer.read(cx).editor.input.clone();
            previous.update(cx, |input, cx| input.focus(window, cx));
            view.set_chat_context(false, ROUTE, CHAT_TAB, window, cx);
            view.set_history_input(Some(1), true, cx);
            view.set_backend_composer_admission(ROUTE, BackendComposerAdmission::Waiting, cx);
            view.completed_backend_draft_receipt(ROUTE, window, cx).unwrap()
        });
        let editor = composer.read(cx).editor.input.clone();
        assert!(editor.read(cx).is_editable());
        assert!(editor.read(cx).focus_handle(cx).is_focused(window));
        editor.update(cx, |input, cx| {
            input.replace_text_in_range(None, "input during read", window, cx);
            input.set_selected_range(0..5, cx);
        });
        main.update(cx, |view, cx| {
            assert!(view.restore_backend_draft(ROUTE, &empty, "late disk draft", &DraftMedia::default(), window, cx).is_none());
        });
        assert_eq!(editor.read(cx).value().as_ref(), "input during read");
        assert_eq!(editor.read(cx).selected_range(), 0..5);
        assert!(composer.read(cx).sender_action(cx).is_none());
    });
}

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
                let aperture = main.update(cx, |view, _| view.chat.command_scroll().bounds());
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
