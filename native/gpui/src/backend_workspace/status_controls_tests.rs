use super::*;
use crate::{
    backend_interactions::{InteractionPanel, WorkspaceAction, WorkspaceRequest},
    backend_models::{ModelAction, ModelSearchKind},
    chat_view::{CHAT_TAB, SessionControls},
    media_dialog::MediaDialog,
};
use gpui::{AnyWindowHandle, AppContext, WindowOptions};
use pion_native_dev::{
    agent_client::ReadOnlyPaths,
    agent_wire::AgentMethod,
    read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner},
};
use std::{cell::RefCell, fs, path::PathBuf, rc::Rc, thread, time::{Duration, Instant, SystemTime}};

const A: &str = "local-draft:12345678-1234-4234-8234-123456789abc";
const B: &str = "local-draft:12345678-1234-4234-8234-123456789abd";

#[test]
fn mode_change_requires_a_current_receipt_and_a_distinct_target() {
    use ConversationMode::{Build, Plan};
    assert!(mode_change(Some(Build), Some(Build), Plan));
    assert!(mode_change(Some(Plan), Some(Plan), Build));
    assert!(!mode_change(Some(Build), Some(Build), Build));
    assert!(!mode_change(Some(Plan), Some(Plan), Plan));
    assert!(!mode_change(Some(Build), Some(Plan), Build));
    assert!(!mode_change(None, Some(Plan), Build));
}

#[test]
fn yolo_toggle_requires_the_current_known_value() {
    assert_eq!(yolo_target(Some(false), Some(false)), Some(true));
    assert_eq!(yolo_target(Some(true), Some(true)), Some(false));
    assert_eq!(yolo_target(Some(false), Some(true)), None);
    assert_eq!(yolo_target(Some(true), None), None);
    assert_eq!(yolo_target(None, None), None);
}

fn pump_until(workspace: &mut Workspace, done: impl Fn(&Workspace) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(workspace) {
        let events = workspace.owner.borrow_mut().poll();
        for event in events {
            assert!(!matches!(event, OwnerEvent::Fault { .. } | OwnerEvent::Rejected { .. }), "{event:?}");
            workspace.observe_prepared_models(true);
            let current = workspace.model_selection().filter(|s| Some(*s) == workspace.model_scope.as_ref()).cloned();
            workspace.models.owner_event(&event, current.as_ref());
            workspace.chat.handle_event(event);
            workspace.sync_selection_hold();
            workspace.dirty = true;
        }
        assert!(Instant::now() < deadline, "fixture receipt did not settle");
        thread::sleep(Duration::from_millis(1));
    }
}

fn settle_models(workspace: &mut Workspace, barrier: u64) {
    assert!(workspace.models.pending());
    // The peer releases the original model reply on this independent control
    // request. Tests never rely on timing to keep the original flight pending.
    workspace.owner.borrow_mut().read(AgentMethod::Status, serde_json::Value::Null, 1_000_000 + barrier).unwrap();
    pump_until(workspace, |workspace| !workspace.models.pending());
}

fn expect_projection(workspace: &mut Workspace, view: &Entity<MainView>, scope: &Selection,
    (can_mode, can_model, can_think): (bool, bool, bool), model: &str, thinking: &str, cx: &mut App,
) {
    workspace.dirty = true;
    workspace.project_chat(view, &scope.route, cx);
    // set_session_controls returns false for the projection already published
    // on this route. The draft receipt below independently checks route adoption.
    assert!(view.read(cx).backend_draft_receipt(&scope.route, cx).is_some());
    assert!(!view.update(cx, |view, _| view.set_session_controls(&scope.route, SessionControls {
        project: scope.target.cwd.clone(), mode: Some(ConversationMode::Build), model: model.into(), thinking: thinking.into(),
        can_mode, can_model, can_think, revision: scope.revision, ..SessionControls::default()
    })));
}

fn request(scope: &Selection, control: SessionControl) -> SessionControlRequest {
    SessionControlRequest { route: scope.route.clone(), revision: scope.revision, mode: Some(ConversationMode::Build), yolo: None, control }
}

fn action(workspace: &mut Workspace, view: &Entity<MainView>, action: ModelAction,
    window: &mut Window, cx: &mut App,
) {
    let (_, controls) = workspace.models.controls().unwrap();
    let (token, ..) = controls.into_iter().find(|(_, candidate, _)| *candidate == action).unwrap();
    workspace.action(&WorkspaceRequest { revision: workspace.chat.selection_revision(), action: WorkspaceAction::Model(token, action) },
        view, window, cx);
}

#[test]
#[ignore = "requires explicit PION_WIRE_TEST_NODE; uses a synthetic stdio peer, no SDK"]
fn workspace_status_pages_share_pending_reads_and_keep_writes_single() {
    let node = PathBuf::from(std::env::var_os("PION_WIRE_TEST_NODE").expect("explicit Node"));
    let root = std::env::temp_dir().join(format!("pion-status-picker-{}-{}", std::process::id(),
        SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos()));
    fs::create_dir(&root).unwrap();
    let entry = root.join("peer.cjs");
    fs::write(&entry, include_str!("status_controls_peer.cjs")).unwrap();
    let paths = ReadOnlyPaths { node, entry: entry.clone(), runtime_entry: entry, user_data: root.clone(),
        sdk_agent_dir: root.clone(), catalog_coding_root: None, catalog_ai_root: None, preview_executable: None,
        external_opener: None, node_pty_root: None, notification_executable: None };
    gpui_platform::headless().run(move |cx| {
        gpui_base::init(cx);
        let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(8)));
        let startup = super::super::Startup::new(owner.clone(), paths.clone(), Some(root.to_str().unwrap().to_owned())).unwrap();
        owner.borrow_mut().connect(paths).unwrap();
        let mut fixture = None;
        let win = cx.open_window(WindowOptions::default(), |window, cx| {
            let view = cx.new(|cx| MainView::new(window, cx, Default::default(), Default::default(), Default::default(), false, Default::default()));
            let panel = cx.new(|cx| InteractionPanel::new(window, cx));
            view.update(cx, |view, cx| {
                view.enable_backend_composer(window, cx);
                view.set_backend_panel(panel.clone(), cx);
                view.set_chat_context(false, A, CHAT_TAB, window, cx);
            });
            let dialog = cx.new(|cx| MediaDialog::new(window, cx, false));
            let auth = cx.new(|cx| InteractionPanel::new(window, cx));
            let terminal = startup.terminal(cx);
            fixture = Some((view.clone(), panel.clone(), startup.attach(panel, dialog, auth, terminal, cx)));
            cx.new(|cx| gpui_base::Root::new(view, window, cx))
        }).unwrap();
        let (view, panel, mut workspace) = fixture.unwrap();
        AnyWindowHandle::from(win).update(cx, |_, window, cx| {
            pump_until(&mut workspace, |w| w.owner.borrow().state() == OwnerState::Ready);
            workspace.chat.select_draft(A).unwrap();
            pump_until(&mut workspace, |w| w.chat.draft_selection_ready() && w.chat.trusted() && w.chat.policy_ready());
            let a = workspace.chat.selection().unwrap().clone();
            workspace.drafts.set_selection(Some(&a)).unwrap();
            expect_projection(&mut workspace, &view, &a, (true, true, true), "", "", cx);
            let empty = view.read(cx).backend_draft_receipt(A, cx).unwrap();
            let draft = view.update(cx, |view, cx| view.restore_backend_draft(
                A, &empty, "保留的原稿", &crate::draft_media::DraftMedia::default(), window, cx)).unwrap();
            let model = request(&a, SessionControl::Model);
            let thinking = request(&a, SessionControl::Thinking);
            let plan = request(&a, SessionControl::Plan);
            // Headless windows report Hidden; exercise the same request path
            // immediately after the outer visibility/activity check.
            workspace.handle_session_control(&model, &view, window, cx);
            assert!(workspace.chat.advance_draft_start());
            pump_until(&mut workspace, |w| w.chat.prepared_backend_id() == Some("backend-a"));
            assert!(workspace.advance_prepared_models(true, cx));
            assert!(workspace.models.pending());
            expect_projection(&mut workspace, &view, &a, (false, true, true), "", "", cx);

            let ticket = workspace.chat.tickets().get();
            workspace.handle_session_control(&thinking, &view, window, cx);
            workspace.project_chat(&view, A, cx);
            assert_eq!(panel.read(cx).model_search(A).unwrap().kind, ModelSearchKind::Thinking);
            workspace.handle_session_control(&plan, &view, window, cx);
            workspace.handle_session_control(&model, &view, window, cx);
            workspace.project_chat(&view, A, cx);
            assert_eq!(panel.read(cx).model_search(A).unwrap().kind, ModelSearchKind::Model);
            assert!(workspace.models.pending());
            assert_eq!(workspace.chat.tickets().get(), ticket);
            assert_eq!(workspace.chat.current_mode(), Some(ConversationMode::Build));

            settle_models(&mut workspace, 1);
            expect_projection(&mut workspace, &view, &a, (true, true, true), "p/one · api", "off", cx);
            // Explicit choice writes now. The already visible picker survives
            // focus loss; switching pages leaves the original wire flight alone.
            let displayed = |workspace: &Workspace| workspace.models.controls().unwrap().1.into_iter()
                .map(|(_, action, label)| (action, label)).collect::<Vec<_>>();
            action(&mut workspace, &view, ModelAction::Choose(1), window, cx);
            assert!(workspace.models.pending() && workspace.models.choices_enabled());
            assert!(workspace.model_action_selection(cx).is_some());
            let opening = workspace.models.search();
            workspace.observe_model_visibility(true); // Still visible in the inactive headless window.
            assert_eq!(workspace.models.search(), opening);
            assert!(workspace.models.pending());
            let ticket = workspace.chat.tickets().get();
            workspace.handle_session_control(&thinking, &view, window, cx);
            expect_projection(&mut workspace, &view, &a, (false, true, true), "p/one · api", "off", cx);
            let scale = workspace.models.thinking_scale().unwrap();
            workspace.action(&WorkspaceRequest { revision: a.revision,
                action: WorkspaceAction::Model(scale.token, ModelAction::Choose(1)) }, &view, window, cx);
            assert!(workspace.models.pending());
            assert_eq!(workspace.models.thinking_scale().unwrap().desired, Some(1));
            assert_eq!(workspace.chat.tickets().get(), ticket);
            workspace.handle_session_control(&model, &view, window, cx);
            // A click carrying the old thinking token must not be reinterpreted as a model click.
            workspace.action(&WorkspaceRequest { revision: a.revision,
                action: WorkspaceAction::Model(scale.token, ModelAction::Choose(1)) }, &view, window, cx);
            workspace.handle_session_control(&thinking, &view, window, cx);
            let reopened = workspace.models.thinking_scale().unwrap();
            assert_ne!(reopened.token, scale.token);
            assert_eq!(reopened.desired, Some(1));

            // A new explicit model choice replaces the queued thinking choice.
            // The chosen model is already in flight, so it must not be sent twice.
            workspace.handle_session_control(&model, &view, window, cx);
            action(&mut workspace, &view, ModelAction::Choose(1), window, cx);
            workspace.handle_session_control(&thinking, &view, window, cx);
            assert_eq!(workspace.models.thinking_scale().unwrap().desired, None);
            assert_eq!(workspace.chat.tickets().get(), ticket);

            settle_models(&mut workspace, 2);
            assert!(!workspace.advance_prepared_models(true, cx));
            assert_eq!(workspace.chat.tickets().get(), ticket);
            expect_projection(&mut workspace, &view, &a, (true, true, true), "p/two · api", "off", cx);
            assert_eq!(panel.read(cx).model_search(A).unwrap().kind, ModelSearchKind::Thinking);
            assert!(workspace.models.completed_search().is_none());
            assert_eq!(view.read(cx).backend_draft_receipt(A, cx), Some(draft.clone()));

            action(&mut workspace, &view, ModelAction::Refresh, window, cx);
            let ticket = workspace.chat.tickets().get();
            workspace.handle_session_control(&model, &view, window, cx);
            assert_eq!(workspace.chat.tickets().get(), ticket);
            let pending_refresh = displayed(&workspace);
            assert!(pending_refresh.iter().map(|(action, _)| *action)
                .eq([ModelAction::Close, ModelAction::Refresh, ModelAction::Choose(0), ModelAction::Current(1)]));
            assert!(workspace.model_action_selection(cx).is_some());
            settle_models(&mut workspace, 3);
            workspace.project_chat(&view, A, cx);
            let search = panel.read(cx).model_search(A).unwrap();
            assert_eq!(search.kind, ModelSearchKind::Model);
            assert_eq!(workspace.models.controls().unwrap().0, "选择会话模型");
            assert_eq!(displayed(&workspace), pending_refresh);
            assert!(workspace.model_action_selection(cx).is_some());
            assert!(workspace.models.choices_enabled()); // No prerequisite Refresh after failure.
            assert_eq!(workspace.chat.selection(), Some(&a));
            assert_eq!(view.read(cx).backend_draft_receipt(A, cx), Some(draft.clone()));

            // The exact-parameter opening still takes the original entry and
            // cannot donate a local page while its read is in flight.
            workspace.open_picker(CommandNavigation::Model { provider_id: Some("p/one".into()) }, A, &view, cx).unwrap();
            expect_projection(&mut workspace, &view, &a, (false, false, false), "p/two · api", "off", cx);
            let opening = panel.read(cx).model_search(A).unwrap();
            let ticket = workspace.chat.tickets().get();
            workspace.handle_session_control(&thinking, &view, window, cx);
            assert_eq!(workspace.models.search(), Some(opening));
            assert_eq!(workspace.chat.tickets().get(), ticket);

            // The positive late reply drains A's slot without adopting A's
            // picker or prepared value into B.
            workspace.chat.select_draft(B).unwrap();
            let b = workspace.chat.selection().unwrap().clone();
            workspace.drafts.set_selection(Some(&b)).unwrap();
            view.update(cx, |view, cx| view.set_chat_context(false, B, CHAT_TAB, window, cx));
            expect_projection(&mut workspace, &view, &b, (false, false, false), "", "", cx);
            let ticket = workspace.chat.tickets().get();
            workspace.handle_session_control(&model, &view, window, cx);
            workspace.handle_session_control(&request(&b, SessionControl::Thinking), &view, window, cx);
            assert_eq!(workspace.chat.tickets().get(), ticket);
            settle_models(&mut workspace, 4);
            pump_until(&mut workspace, |w| w.chat.draft_selection_ready());
            expect_projection(&mut workspace, &view, &b, (true, true, true), "", "", cx);
            assert!(panel.read(cx).model_search(B).is_none());
            assert!(workspace.models.search().is_none());
            assert_eq!(workspace.chat.selection(), Some(&b));
            assert_eq!(workspace.drafts.sources().iter().find(|s| s.route == A), Some(&a));
            assert_eq!(view.read(cx).backend_draft_receipt(A, cx), Some(draft));
        }).unwrap();
        owner.borrow_mut().finish_blocking().unwrap();
        fs::remove_dir_all(root).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}
