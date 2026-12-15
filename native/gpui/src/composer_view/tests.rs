use super::*;
#[test]
fn composer_keeps_chooser_completion_separate_from_chat_status() {
    let source = include_str!("../composer_view.rs").split_once("fn select_attachment(").unwrap().1
        .split_once("fn backend_slot(").unwrap().0;
    assert!(!source.contains("notice"));
    assert!(!source.contains("已取消选择"));
    assert!(source.contains("PickerOutcome::Selected(_) | PickerOutcome::Cancelled"));
    assert!(source.contains("attachment.borrow_mut().selection_finished()"));
    assert!(source.contains("file chooser reply unknown; original request retained"));
}

#[test]
fn backend_send_allows_resource_commands_but_not_desktop_commands() {
    for text in [" /MODEL provider/id\nextra", "/plan", "/stats"] {
        assert!(!backend_sendable(text, false));
        assert!(!backend_sendable(text, true));
    }
    for text in ["", " \n\t"] {
        assert!(!backend_sendable(text, false));
        assert!(backend_sendable(text, true));
    }
    for text in ["中文\n👩🏽‍💻", "/my-resource hello", "ordinary text /model"] {
        assert!(backend_sendable(text, false));
    }
}

#[test]
fn quit_is_independent_of_draft_and_command_admission() {
    use BackendComposerAdmission::{Ready, Waiting, Unavailable};
    for admission in [Ready, Waiting, Unavailable] {
        assert_eq!(classify_editor_submit(admission, false, 5, "/quit", false),
            Some(SenderAction::Command(5)));
    }
}

#[test]
fn streaming_button_stops_and_enter_submits_only_when_send_is_admitted() {
    use BackendComposerAdmission::{Ready, Stop, StopAndSend, Waiting};
    assert_eq!(classify_sender(Waiting, true, 5, "draft", true), None);
    for text in ["/plan", " /MODEL provider/id\nextra", "/my-resource", "/quit"] {
        for command_admitted in [false, true] {
            let button = classify_sender(Stop, command_admitted, 5, text, true);
            assert_eq!(button, Some(SenderAction::Stop));
            assert_eq!(classify_editor_submit(Stop, command_admitted, 5, text, true), None);
        }
    }
    assert_eq!(classify_editor_submit(Ready, true, 5, "/plan", false), Some(SenderAction::Command(5)));
    assert_eq!(classify_editor_submit(Ready, false, 5, "/plan", true), None);
    for text in ["while streaming", "/my-resource"] {
        assert_eq!(classify_sender(StopAndSend, false, 5, text, false), Some(SenderAction::Stop));
        assert_eq!(classify_editor_submit(StopAndSend, false, 5, text, false), Some(SenderAction::Send));
    }
    assert_eq!(classify_editor_submit(StopAndSend, false, 5, " ", false), None);
    assert_eq!(classify_editor_submit(StopAndSend, false, 5, "", true), Some(SenderAction::Send));
    assert_eq!(classify_editor_submit(StopAndSend, false, 5, "/plan", false), None);
    for (text, admitted) in [("/plan", true), (" /MODEL provider/id", true), ("/quit", false)] {
        assert_eq!(classify_sender(StopAndSend, admitted, 5, text, false), Some(SenderAction::Stop));
        assert_eq!(classify_editor_submit(StopAndSend, admitted, 5, text, false), Some(SenderAction::Command(5)));
    }
}

#[test]
fn folded_capsule_sets_radius_and_proportional_width_for_each_header() {
    for (header, radius) in [(HEADER_HEIGHT, 77.), (COMPACT_HEADER_HEIGHT, 70.), (0., 51.)] {
        let shape = ComposerShape::new(header);
        let folded = COMPOSER_MIN_HEIGHT + header;
        for h in [folded, folded + 36., folded + 192.] { assert_eq!(shape.corner(720., h), radius); }
        assert_eq!(shape.corner(66., folded), 33.);
        assert_eq!(shape.corner(720., 96.), 48.);
        assert!((shape.max_width().as_f32() / folded - 1710. / 102.).abs() < 1e-5);
    }
}

#[test]
fn composer_layout_uses_one_and_half_scale() {
    for (base, expected) in [(1140.0, 1710.0), (68.0, 102.0), (16.0, 24.0), (38.0, 57.0), (44.0, 66.0)] {
        assert_eq!(f32::from(composer_px(base)), expected);
    }
}

#[test]
fn pane_budget_reserves_header_and_editor_without_deducting_topbar_twice() {
    assert_eq!(status_header_height(140.), None);
    assert_eq!(status_header_height(141.), Some(COMPACT_HEADER_HEIGHT));
    assert_eq!(status_header_height(154.), Some(COMPACT_HEADER_HEIGHT));
    assert_eq!(status_header_height(155.), Some(HEADER_HEIGHT));
    assert_eq!(ComposerBudget::new(155., Some(HEADER_HEIGHT)).rows(36., 30., 20), 2);
    assert_eq!(ComposerBudget::new(178., Some(HEADER_HEIGHT)).rows(36., 30., 20), 2);
    assert_eq!(ComposerBudget::new(214., Some(HEADER_HEIGHT)).rows(36., 30., 20), 3);
    let tall = ComposerBudget::new(1100., Some(HEADER_HEIGHT));
    assert_eq!(tall.rows(36., 18., 20), 20);
    assert_eq!(tall.rows(36., 18., 24), 24);
    let short = ComposerBudget::new(141., Some(COMPACT_HEADER_HEIGHT));
    let space = ChatView::default().status_space(COMPACT_HEADER_HEIGHT, short.editor - COMPOSER_MIN_HEIGHT);
    assert!(!ChatView::status_action_fits(space, StatusAction::Detail));
}

#[cfg(target_os = "linux")]
#[test]
fn session_effect_stages_exact_parked_draft_without_rewinding_clock() {
    use serde_json::json;
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let window = cx.open_window(gpui::WindowOptions::default(), |window, cx| {
            let view = cx.new(|cx| MainView::new(window, cx, ComposerBounds::default(),
                AttachmentControl::default(), Picker::default(), false, ChatFrameState::default()));
            cx.new(|cx| gpui_base::Root::new(view, window, cx))
        }).unwrap();
        window.update(cx, |root, window, cx| {
            let main = root.view().clone().downcast::<MainView>().ok().unwrap();
            main.update(cx, |main, cx| {
                const SOURCE: &str = "session:source";
                const DESTINATION: &str = "session:destination";
                main.enable_backend_composer(window, cx);
                main.set_chat_context(false, "session:parked", CHAT_TAB, window, cx);
                let empty = main.backend_draft_receipt("session:parked", cx).unwrap();
                let parked = main.restore_backend_draft("session:parked", &empty, "keep me", &DraftMedia::default(), window, cx).unwrap();
                main.set_chat_context(false, SOURCE, CHAT_TAB, window, cx);
                let composer = main.composer.clone();
                let source_input = composer.read(cx).editor.input.clone();
                let source = main.backend_draft_receipt(SOURCE, cx).unwrap();
                let id = "attachment-00000000-0000-4000-8000-000000000001";
                let media = DraftMedia::parse(&json!([{ "id": id, "name": "fixture.png", "mimeType": "image/png",
                    "width": 1, "height": 1, "byteLength": 10 }]), &json!([])).unwrap();
                // A newer parked slot can leave the shared clock above the source receipt.
                let old_clock = composer.read(cx).revision_clock.get();
                composer.read(cx).revision_clock.set(old_clock + 5);
                let before = composer.read(cx).revision_clock.get();
                let stale = DraftReceipt { revision: source.revision - 1, ..source.clone() };
                for (route, receipt, destination) in [(SOURCE, &stale, DESTINATION),
                    ("session:parked", &parked, DESTINATION), (SOURCE, &source, "session:parked"), (SOURCE, &source, SOURCE)] {
                    assert!(main.stage_backend_session_effect(route, receipt, destination, "effect", &media, window, cx).is_none());
                }
                composer.update(cx, |view, cx| {
                    view.editor.saw_preedit = true;
                    assert!(!view.composition_blocks(true, window, cx));
                    assert!(!view.editor.saw_preedit);
                });
                assert_eq!(composer.read(cx).revision_clock.get(), before);
                let staged = main.stage_backend_session_effect(SOURCE, &source, DESTINATION, "effect", &media, window, cx).unwrap();
                assert_eq!(staged.revision, source.revision + 1);
                assert_eq!(staged.text, "effect");
                assert_eq!(staged.attachment_ids, [id]);
                assert_eq!(composer.read(cx).editor.input, source_input);
                assert_eq!(main.backend_draft_receipt(SOURCE, cx), Some(source.clone()));
                assert_eq!(main.backend_draft_receipt("session:parked", cx), Some(parked));
                let staged_input = composer.read(cx).backend_slot(DESTINATION).unwrap().input.clone();
                assert!(!staged_input.read(cx).is_editable());
                let high_water = composer.read(cx).revision_clock.get();
                assert_eq!(high_water, before + 2);
                main.set_chat_context(false, DESTINATION, CHAT_TAB, window, cx);
                assert_eq!(composer.read(cx).editor.input, staged_input);
                assert_eq!(main.backend_draft_receipt(DESTINATION, cx), Some(staged.clone()));
                assert!(main.clear_backend_draft(DESTINATION, &staged, window, cx));
                assert_eq!(main.backend_draft_receipt(DESTINATION, cx).unwrap().revision, high_water + 1);
                assert_eq!(main.backend_draft_receipt(SOURCE, cx), Some(source));
            });
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}
