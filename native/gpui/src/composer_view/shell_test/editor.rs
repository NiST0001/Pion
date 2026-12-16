use super::*;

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
        let step = |up, window: &mut Window, cx: &mut App| composer.update(cx, |v, cx|
            matches!(v.step_input_history(&rows, up, None, |_| true, window, cx), Some(InputStep::Applied)));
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
fn input_history_swaps_whole_messages_and_restores_original_image_bindings() {
    use crate::chat_view::{BackendHistory, BackendRow, history_image_strip::Strip};
    use crate::draft_media::DraftMediaItem;
    with_backend_composer(|main, window, cx| {
        let route = "session:photos";
        let item = |id: &str| DraftMediaItem { id: id.into(), name: id.into() };
        let original = DraftMedia { attachments: vec![item("draft.png")], references: vec![item("draft.txt")] };
        let recalled = DraftMedia { attachments: vec![item("first.png"), item("second.gif")], references: vec![] };
        let rows = [(1, "早一条"), (2, "")].map(|(key, text)| BackendRow {
            render_key: Some(key), user: true, text: text.into(), latest_page: true, sdk_id: Some(key.to_string()),
            message_time: None, turn_time: None, turn_files: None, tool_group: None, reasoning_summary: None,
            user_images: (key == 2).then(|| Strip::new([(0, None), (1, None)].into_iter(), 0)),
        });
        main.update(cx, |view, cx| {
            view.set_chat_context(false, route, CHAT_TAB, window, cx);
            view.set_backend_chat(route, rows.into(), BackendHistory::Ready, String::new(), false, None);
            view.composer.update(cx, |v, cx| {
                v.headless_sender = true;
                v.editor.input.update(cx, |editor, cx| editor.focus(window, cx));
            });
            let draft = view.backend_draft_receipt(route, cx).unwrap();
            assert!(view.replace_backend_media(route, &draft, &original, window, cx));
            let draft = view.backend_draft_receipt(route, cx).unwrap();
            assert!(view.insert_backend_media_reference(route, &draft, "draft.png", None, window, cx));
        });
        let input = main.read(cx).composer.read(cx).editor.input.clone();
        input.update(cx, |state, cx| state.set_selected_range(0..0, cx));
        main.update(cx, |view, cx| {
            let draft = view.backend_draft_receipt(route, cx).unwrap();
            assert!(draft.text.contains("@\"图像 1\""));
            assert!(matches!(view.recall_input(route, true, None, |_| true, window, cx),
                Some(InputStep::Fetch { key: 2, entry_id }) if entry_id == "2"));
            assert_eq!(view.backend_media(route, cx), Some(original.clone()));
            assert!(view.finish_input_recall(route, &draft, 2, "2", "", &recalled, window, cx));
            let images = view.backend_draft_receipt(route, cx).unwrap();
            assert!(images.text.is_empty() && images.reference_ids.is_empty());
            assert_eq!(images.attachment_ids, recalled.attachment_ids());
            assert!(matches!(view.recall_input(route, true, None, |_| true, window, cx), Some(InputStep::Applied)));
            assert!(view.backend_media(route, cx).unwrap().is_empty());
            assert!(!view.finish_input_recall(route, &draft, 2, "2", "", &recalled, window, cx));
            assert!(matches!(view.recall_input(route, false, None, |_| true, window, cx), Some(InputStep::Fetch { key: 2, .. })));
            // A second ↓ overtakes the fetch and restores the parked draft.
            assert!(matches!(view.recall_input(route, false, Some(2), |_| true, window, cx), Some(InputStep::Applied)));
            assert_eq!(view.backend_media(route, cx), Some(original));
            let restored = view.backend_draft_receipt(route, cx).unwrap();
            assert_eq!(restored.text, draft.text);
            assert_eq!(view.take_retired_media(cx), recalled);
            assert!(view.replace_backend_media(route, &restored, &DraftMedia::default(), window, cx));
            assert!(!input.read(cx).value().contains("图像 1"));
        });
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
