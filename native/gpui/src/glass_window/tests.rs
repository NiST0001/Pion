use super::*;
use gpui::Render;

#[test]
fn manual_task_writes_belong_to_the_task_pane_even_without_git() {
    use crate::business_wire::BusinessRequest;
    use serde_json::json;
    let request = |domain, operation| BusinessRequest {
        ticket: 1, method: crate::agent_wire::AgentMethod::BusinessRequest,
        params: json!({"domain":domain, "operation":operation}),
    };
    let mut edit = request("tasks", "edit");
    edit.params["args"] = json!({"backendId":"active", "change":{"action":"create","subject":"检查","description":""}});
    assert_eq!(dock_request_tab(&edit), Some(TabId::Tasks));
    assert_eq!(dock_request_tab(&request("tasks", "history.read")), None);
    assert_eq!(dock_request_tab(&request("git", "history")), Some(TabId::GitTree));
    assert_eq!(dock_request_tab(&request("git", "stage")), Some(TabId::Review));
}

#[test]
fn history_wake_keeps_timer_priority_and_falls_back_on_disconnect() {
    fn once(timer: impl Future<Output = ()>, wake: &mut Option<HistoryWakeReceiver>) -> Poll<bool> {
        let timer = pin!(timer);
        let wait = wait_for_owner_pump(timer, wake);
        pin!(wait).poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
    }
    let mut owner = pion_native_dev::read_only_owner::ReadOnlyOwner::new_interactive(1);
    let mut wake = Some(owner.attach_history_wake().unwrap());
    let worker = owner.history_wake_notifier().unwrap();
    for _ in 0..1000 {
        worker.notify();
        assert_eq!(once(std::future::pending(), &mut wake), Poll::Ready(false));
    }
    assert_eq!(once(std::future::ready(()), &mut wake), Poll::Ready(true));
    assert_eq!(once(std::future::pending(), &mut wake), Poll::Pending);
    worker.notify();
    assert_eq!(once(std::future::ready(()), &mut wake), Poll::Ready(true));
    assert_eq!(once(std::future::pending(), &mut wake), Poll::Pending);
    worker.notify();
    assert_eq!(once(std::future::pending(), &mut wake), Poll::Ready(false));
    drop(owner);
    worker.notify();
    assert_eq!(once(std::future::pending(), &mut wake), Poll::Pending);
    assert!(wake.is_none());
    assert_eq!(once(std::future::ready(()), &mut wake), Poll::Ready(true));
}

#[test]
fn chat_binding_keeps_the_source_draft_until_the_backend_adopts_a_route() {
    use crate::draft_media::DraftMedia;
    use serde_json::json;

    const A: &str = "session:/fixture/a.jsonl\0a";
    const B: &str = "session:/fixture/b.jsonl\0b";
    const C: &str = "session:/fixture/c.jsonl\0c";
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let mut entities = None;
        let win = cx.open_window(WindowOptions::default(), |window, cx| {
            let page = cx.new(|cx| {
                let mut view = MainView::new(window, cx, Default::default(), Default::default(),
                    Picker::default(), false, Default::default());
                view.enable_backend_composer(window, cx);
                view
            });
            let rail = cx.new(|cx| {
                let mut view = SidebarView::new(window, cx, Default::default(), false);
                view.start_in_sessions();
                view.set_backend_sessions("/fixture", [A, B, C].into_iter().map(|r| (r.into(), r.into())).collect());
                view
            });
            entities = Some((page.clone(), rail));
            cx.new(|cx| gpui_base::Root::new(page, window, cx))
        }).unwrap();
        let (page, rail) = entities.unwrap();
        win.update(cx, |_, window, cx| {
            let dock = DockHandle::default();
            sync_chat_page(&page, &rail, &dock, Some(A), window, cx);
            let media = DraftMedia::parse(&json!([{"id":"attachment-0a0529ec-99dd-4049-a3ba-bba56991caa1",
                "name":"image.png","mimeType":"image/png","width":1,"height":1,"byteLength":16}]), &json!([])).unwrap();
            let source = page.read(cx).backend_draft_entity(A, cx).unwrap();
            let original = page.update(cx, |view, cx| {
                let empty = view.backend_draft_receipt(A, cx).unwrap();
                view.restore_backend_draft(A, &empty, "原稿 📝", &media, window, cx).unwrap()
            });
            for highlight in [Some(B), None, Some(C)] {
                rail.update(cx, |view, _| { view.select_backend_route(highlight); });
                assert_eq!(rail.read(cx).active_session().as_deref(), highlight);
                sync_chat_page(&page, &rail, &dock, Some(A), window, cx);
                assert_eq!(page.read(cx).backend_draft_entity(A, cx), Some(source));
                assert_eq!(page.read(cx).backend_draft_receipt(A, cx), Some(original.clone()));
                assert!(page.read(cx).backend_draft_entity(B, cx).is_none());
                assert!(page.read(cx).backend_draft_entity(C, cx).is_none());
            }
            sync_chat_page(&page, &rail, &dock, Some(C), window, cx);
            assert_ne!(page.read(cx).backend_draft_entity(C, cx).unwrap(), source);
            sync_chat_page(&page, &rail, &dock, Some(A), window, cx);
            assert_eq!(page.read(cx).backend_draft_entity(A, cx), Some(source));
            assert_eq!(page.read(cx).backend_draft_receipt(A, cx), Some(original));
            assert_eq!(page.read(cx).backend_media(A, cx), Some(media));
        }).unwrap();
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}

#[test]
fn hidden_terminal_checks_only_rendered_workspace_descendants() {
    struct FocusTree(FocusHandle, FocusHandle, FocusHandle);
    impl Render for FocusTree {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().track_focus(&self.0)
                .child(div().track_focus(&self.1))
                .child(div().key_context(dock_view::TERMINAL_PANE_KEYS).child(div().track_focus(&self.2)))
        }
    }
    gpui_platform::headless().run(|cx| {
        let win = cx.open_window(WindowOptions::default(), |window, cx| cx.new(|cx| {
            let tree = FocusTree(cx.focus_handle(), cx.focus_handle(), cx.focus_handle());
            window.focus(&tree.1, cx);
            assert!(!terminal_has_workspace_focus(&tree.0, window, cx));
            tree
        })).unwrap();
        win.update(cx, |tree, window, cx| {
            for (handle, expected) in [(&tree.0, false), (&tree.1, false), (&tree.2, true)] {
                window.focus(handle, cx);
                assert_eq!(terminal_has_workspace_focus(&tree.0, window, cx), expected);
            }
        }).unwrap();
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}

#[test]
fn workspace_tab_keys_outrank_root_and_preserve_textarea_in_the_real_keymap() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let keymap = cx.key_bindings();
        let resolve = |key: &'static str, path: &[&str]| {
            let stroke = gpui::Keystroke::parse(key).unwrap();
            let contexts: Vec<_> = path.iter().map(|name| gpui::KeyContext::parse(name).unwrap()).collect();
            let (bindings, pending) = keymap.borrow().bindings_for_input(&[stroke], &contexts);
            assert!(!pending);
            bindings.into_iter().map(|binding| binding.action().name()).collect::<Vec<_>>()
        };
        let textarea = ["Root", "PionGlassWorkspace PionGlassTabKeys", "Input"];
        let baseline = resolve("tab", &textarea);
        assert!(baseline[0].ends_with("IndentInline"));
        let foreign_input = ["Root", WORKSPACE_KEYS, "Input"];
        let outer_input = ["Root", "Input"];
        let other_ctrl_keys = ["ctrl-shift-tab", "ctrl-alt-tab", "ctrl-1", "ctrl-9"];
        let other_baseline = other_ctrl_keys.map(|key| resolve(key, &textarea));
        assert!(resolve("ctrl-tab", &textarea).is_empty());
        // A focused workspace reserves the chord before raw capture, even
        // against an action bound deeper in its Input context.
        cx.bind_keys([gpui::KeyBinding::new("ctrl-tab", gpui_base::input::IndentInline, Some("Input"))]);
        // A context-free fallback is resolved at the focused depth.
        // Register it early so the scene reservation wins at equal depth.
        cx.bind_keys([
            gpui::KeyBinding::new("tab", gpui_base::input::IndentInline, None),
            gpui::KeyBinding::new("shift-tab", gpui_base::input::OutdentInline, None),
        ]);
        init_workspace_keys(cx);
        assert!(resolve("ctrl-tab", &textarea).is_empty());
        let project_search = ["Root", WORKSPACE_KEYS, "PionProjectSearch", "Input"];
        assert!(resolve("ctrl-tab", &project_search).is_empty());
        assert_eq!(resolve("tab", &project_search), resolve("tab", &foreign_input));
        assert!(!resolve("ctrl-tab", &foreign_input).is_empty());
        assert!(!resolve("ctrl-tab", &outer_input).is_empty());
        assert!(resolve("ctrl-tab", &[]).is_empty());
        assert_eq!(other_ctrl_keys.map(|key| resolve(key, &textarea)), other_baseline);
        let scene = ["Root", "PionGlassWorkspace PionGlassTabKeys"];
        let terminal = ["Root", "PionGlassWorkspace PionGlassTabKeys", "PionTerminal"];
        let terminal_without_shell_focus = ["Root", WORKSPACE_KEYS, "PionTerminal"];
        assert!(resolve("ctrl-c", &terminal_without_shell_focus).is_empty());
        assert!(!resolve("ctrl-c", &textarea).is_empty());
        assert_eq!(resolve("tab", &textarea)[0], baseline[0]);
        assert!(resolve("shift-tab", &textarea)[0].ends_with("OutdentInline"));
        for key in ["tab", "shift-tab"] {
            assert!(resolve(key, &scene).is_empty());
            assert!(resolve(key, &terminal).is_empty());
            assert!(resolve(key, &terminal_without_shell_focus).is_empty());
            assert!(!resolve(key, &foreign_input).is_empty());
            assert!(!resolve(key, &["Root"]).is_empty());
            assert!(!resolve(key, &[]).is_empty()); // No workspace reservation outside its scene.
        }
        for key in ["ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4", "ctrl-5", "ctrl-6", "ctrl-7", "ctrl-8", "ctrl-9", "f12"] {
            assert!(resolve(key, &textarea).is_empty(), "{key} must reach workspace capture");
        }
        assert_eq!(resolve("tab", &["Root", "Input"])[0], baseline[0]);
        assert!(!resolve("shift-enter", &textarea).is_empty());
        let slash = ["Root", "PionGlassWorkspace PionGlassTabKeys", "PionSlashActive", "Input"];
        assert!(resolve("tab", &slash).is_empty(), "completion gets raw Tab before navigation");
        for key in ["up", "down", "enter", "escape"] {
            assert!(!resolve(key, &textarea).is_empty());
            assert!(resolve(key, &slash).is_empty(), "visible slash panel owns {key}");
        }
        assert_eq!(resolve("shift-enter", &slash), resolve("shift-enter", &textarea));
        // calloop resets its stop flag when run starts; quit on its first turn.
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
fn keyword_direction_uses_only_plain_n_or_shift_n() {
    for (chord, step) in [("n", Some(false)), ("shift-n", Some(true)), ("ctrl-n", None),
        ("alt-n", None), ("escape", None), ("i", None)] {
        assert_eq!(keyword_step(&gpui::Keystroke::parse(chord).unwrap()), step);
    }
}

#[test]
fn chat_mode_admits_only_a_fresh_exact_binding_press() {
    let mut event = KeyDownEvent {
        keystroke: gpui::Keystroke::parse("ctrl-tab").unwrap(),
        is_held: false,
        prefer_character_input: false,
    };
    assert!(is_chat_mode_press(&event));
    event.is_held = true;
    assert!(!is_chat_mode_press(&event));
    event.is_held = false;
    event.prefer_character_input = true;
    assert!(!is_chat_mode_press(&event));
    event.prefer_character_input = false;
    event.keystroke.modifiers.function = true;
    assert!(!is_chat_mode_press(&event));
    for key in ["tab", "shift-tab", "ctrl-shift-tab", "ctrl-alt-tab", "super-ctrl-tab", "ctrl-1"] {
        event.keystroke = gpui::Keystroke::parse(key).unwrap();
        assert!(!is_chat_mode_press(&event), "{key}");
    }
}
