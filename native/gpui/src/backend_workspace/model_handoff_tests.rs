use super::*;
use crate::chat_view::CHAT_TAB;
use gpui::{AnyWindowHandle, AppContext, WindowOptions};
use pion_native_dev::agent_wire::AgentMethod;
use std::{fs, path::PathBuf, thread, time::SystemTime};

const A: &str = "local-draft:12345678-1234-4234-8234-123456789abc";
const B: &str = "local-draft:12345678-1234-4234-8234-123456789abd";

fn pump(w: &mut Workspace, done: impl Fn(&Workspace) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(w) {
        let events = w.owner.borrow_mut().poll();
        for event in events {
            assert!(!matches!(event, OwnerEvent::Fault { .. } | OwnerEvent::Rejected { .. }), "{event:?}");
            w.model_owner_event(&event, true);
            if let Some(BackendEvent::SendFinished { route, receipt, outcome, allocated_backend, .. }) = w.chat.handle_event(event) {
                assert!(matches!(outcome, SendOutcome::Accepted(Some(_))));
                assert_eq!(allocated_backend.as_deref(), Some("backend-a"));
                assert!(matches!(w.settle_send_draft(&route, &receipt, &outcome, allocated_backend.as_deref(), None), SendAck::ClearPending));
            }
        }
        w.advance_draft_authority_renewal();
        w.reconcile_draft_authority_renewal();
        assert!(Instant::now() < deadline, "fixture receipt did not settle: {:?}", w.chat.error());
        thread::sleep(Duration::from_millis(1));
    }
}

fn barrier(w: &Workspace, n: u64) {
    w.owner.borrow_mut().read(AgentMethod::Status, Value::Null, 1_000_000 + n).unwrap();
}

fn model<'a>(w: &'a Workspace, s: &Selection) -> Option<&'a str> {
    w.model_runtime_status(s)?.model.as_deref()
}

fn send(w: &mut Workspace, content: &Entity<MainView>, sidebar: &Entity<SidebarView>, draft: &DraftReceipt,
    window: &mut Window, cx: &mut App,
) {
    w.dirty = true;
    // The headless platform reports Hidden. Check the projection that admits
    // Enter, then forward the exact event emitted by an admitted editor.
    assert!(matches!(w.project_chat(content, A, cx), Some(Admit::Ready | Admit::StopAndSend)));
    w.composer(&BackendComposerEvent::Send { queue: false, route: A.into(), draft: draft.clone() }, content, sidebar, window, cx);
    assert!(w.chat.mutation_pending());
    w.project_chat(content, A, cx);
    let rows = content.read(cx).backend_publication(A).unwrap().0.upgrade().unwrap();
    assert_eq!(rows.base.len(), 1);
    assert!(rows.base[0].user && rows.base[0].sdk_id.is_none());
    assert_eq!(rows.base[0].text, draft.text);
}

fn exercise(w: &mut Workspace, ordering: &str, content: &Entity<MainView>, sidebar: &Entity<SidebarView>,
    window: &mut Window, cx: &mut App,
) {
    pump(w, |w| w.owner.borrow().state() == OwnerState::Ready);
    w.chat.select_draft(A).unwrap();
    pump(w, |w| w.chat.draft_selection_ready() && w.chat.trusted() && w.chat.policy_ready());
    let a = w.chat.selection().unwrap().clone();
    w.drafts.set_selection(Some(&a)).unwrap();
    let empty = content.read(cx).backend_draft_receipt(A, cx).unwrap();
    let draft = content.update(cx, |view, cx| view.restore_backend_draft(
        A, &empty, "first send", &DraftMedia::default(), window, cx)).unwrap();
    if ordering != "switch" {
        // Open while Send is in flight, as allowed by the independent model lane.
        send(w, content, sidebar, &draft, window, cx);
    }
    w.models.open(&a, CommandNavigation::Model { provider_id: None }).unwrap();
    w.model_scope = Some(a.clone());
    pump(w, |w| !w.models.pending());
    assert_eq!(model(w, &a), Some("p/one · api"));
    let opening = w.models.search().unwrap();
    w.models.act(&a, opening.opening, ModelAction::Choose(1)).unwrap();
    w.models.act(&a, opening.opening, ModelAction::Choose(2)).unwrap();
    let picked = BackendPickedFiles { route: A.into(), selection: a.revision, draft: draft.clone(),
        paths: vec![PathBuf::from(&a.target.cwd).join("fixture.png")], dropped: false };
    if ordering == "switch" {
        assert!(w.models.apply_pending());
        assert_eq!(w.reference_selection(content, cx), Some(&a));
        w.picked_files(&picked, content, window, cx);
        assert!(w.media.is_busy(), "the held setter leaves attachment preparation eligible");
        w.dirty = true;
        // The picked file is still being prepared. Only the current text is sendable.
        assert!(matches!(w.project_chat(content, A, cx), Some(Admit::Ready)));
        assert_eq!(content.read(cx).backend_draft_receipt(A, cx).as_ref(), Some(&draft));
        w.media.retire(); // No attachment dispatch; exercise the original draft's Send.
        send(w, content, sidebar, &draft, window, cx);
        assert!(w.models.apply_pending());
    }

    barrier(w, 1);
    if ordering == "model-first" {
        pump(w, |w| !w.models.pending());
        assert!(w.chat.mutation_pending() && w.chat.session_path().is_none());
        assert_eq!(model(w, &a), Some("p/two · api"));
    } else {
        pump(w, |w| w.chat.session_path().is_some());
        let bound = w.chat.selection().unwrap();
        assert!(bound.target.session_path.is_some());
        assert_eq!(bound.revision, a.revision, "auxiliary renewal must wait for the actual model flight");
        assert!(w.models.apply_pending());
        if ordering == "switch" {
            let epoch = w.chat.epoch();
            assert!(w.interaction_source_current(true, epoch, a.revision));
            assert!(!w.interaction_source_current(false, epoch, a.revision));
            assert!(!w.interaction_source_current(true, epoch + 1, a.revision));
            assert!(!w.interaction_source_current(true, epoch, a.revision + 1));
            w.chat.select_draft(B).unwrap();
            pump(w, |w| w.chat.draft_selection_ready());
            assert!(w.models.pending(), "user selection registered while the original setter was pending");
            assert!(!w.interaction_source_current(true, epoch, a.revision));
            let b = w.chat.selection().unwrap().clone();
            w.drafts.set_selection(Some(&b)).unwrap();
            content.update(cx, |view, cx| view.set_chat_context(false, B, CHAT_TAB, window, cx));
            w.picked_files(&picked, content, window, cx);
            assert!(!w.media.is_busy(), "old attachment intent is stale after selection change");
            w.composer(&BackendComposerEvent::Send { queue: false, route: A.into(), draft }, content, sidebar, window, cx);
            assert!(!w.chat.mutation_pending(), "old route is ineligible for Send");
            barrier(w, 2);
            pump(w, |w| !w.models.pending());
            assert_eq!(w.chat.route(), Some(B));
            assert!(w.chat.send_previews().is_empty());
            assert!(w.models.controls().is_none());
            assert!(model(w, w.chat.selection().unwrap()).is_none());
            return;
        }
        assert_eq!(w.model_scope.as_ref(), Some(bound));
        assert_eq!(w.models.search(), Some(opening));
    }

    barrier(w, 2);
    pump(w, |w| w.parked_model_selection().is_some());
    let bound = w.parked_model_selection().unwrap();
    assert_eq!(bound.revision, a.revision);
    assert_eq!(model(w, bound), Some("p/two · api"));
    assert!(!w.models.pending());
    assert!(w.model_action_selection().is_none());

    barrier(w, 3);
    pump(w, |w| w.model_selection().is_some());
    let renewed = w.chat.selection().unwrap().clone();
    assert_eq!(renewed.revision, a.revision + 1);
    assert_eq!(w.chat.send_previews()[0].1, draft.text, "a registration alone cannot publish an SDK user");
    assert_eq!(w.model_scope.as_ref(), Some(&renewed));
    assert_eq!(model(w, &renewed), Some("p/two · api"));
    assert_eq!(w.models.search(), Some(opening));
    assert!(w.advance_models(true, false));
    pump(w, |w| !w.models.pending());
    assert_eq!(model(w, &renewed), Some("p/three · api"));
    assert!(!w.advance_models(true, false));
}

#[test]
#[ignore = "requires explicit PION_WIRE_TEST_NODE; uses a synthetic stdio peer, no SDK"]
fn model_handoff_real_send_and_models_receipts() {
    let node = PathBuf::from(std::env::var_os("PION_WIRE_TEST_NODE").expect("explicit Node"));
    for ordering in ["send-first", "model-first", "switch"] {
        let root = std::env::temp_dir().join(format!("pion-model-handoff-{}-{}", std::process::id(),
            SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir(&root).unwrap();
        let entry = root.join("peer.cjs");
        fs::write(&entry, format!("const ordering = {ordering:?};\n{}", include_str!("model_handoff_peer.cjs"))).unwrap();
        let paths = ReadOnlyPaths { node: node.clone(), entry: entry.clone(), runtime_entry: entry, user_data: root.clone(),
            sdk_agent_dir: root.clone(), catalog_coding_root: None, catalog_ai_root: None, preview_executable: None,
            external_opener: None, node_pty_root: None, notification_executable: None };
        gpui_platform::headless().run(move |cx| {
            gpui_base::init(cx);
            let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(8)));
            let startup = Startup::new(owner.clone(), paths.clone(), Some(root.to_str().unwrap().to_owned())).unwrap();
            owner.borrow_mut().connect(paths).unwrap();
            let mut fixture = None;
            let win = cx.open_window(WindowOptions::default(), |window, cx| {
                let content = cx.new(|cx| MainView::new(window, cx, Default::default(), Default::default(), Default::default(), false, Default::default()));
                let sidebar = cx.new(|cx| SidebarView::new(window, cx, Default::default(), false));
                let panel = cx.new(|cx| InteractionPanel::new(window, cx));
                content.update(cx, |view, cx| {
                    view.enable_backend_composer(window, cx);
                    view.set_backend_panel(panel.clone(), cx);
                    view.set_chat_context(false, A, CHAT_TAB, window, cx);
                });
                let dialog = cx.new(|cx| MediaDialog::new(window, cx, false));
                let auth = cx.new(|cx| InteractionPanel::new(window, cx));
                let terminal = startup.terminal(cx);
                fixture = Some((startup.attach(panel, dialog, auth, terminal, cx), content.clone(), sidebar));
                cx.new(|cx| gpui_base::Root::new(content, window, cx))
            }).unwrap();
            let (mut w, content, sidebar) = fixture.unwrap();
            AnyWindowHandle::from(win).update(cx, |_, window, cx| {
                exercise(&mut w, ordering, &content, &sidebar, window, cx);
            }).unwrap();
            owner.borrow_mut().finish_blocking().unwrap();
            fs::remove_dir_all(root).unwrap();
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }
}
