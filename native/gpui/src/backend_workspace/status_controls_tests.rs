use super::*;
use crate::{
    backend_interactions::{InteractionPanel, WorkspaceAction, WorkspaceRequest},
    backend_media::MediaContext,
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
const STATUS_PEER: &str = include_str!("status_controls_peer.cjs");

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
    assert_eq!(switch_target(Some(false), Some(false)), Some(true));
    assert_eq!(switch_target(Some(true), Some(true)), Some(false));
    assert_eq!(switch_target(Some(false), Some(true)), None);
    assert_eq!(switch_target(Some(true), None), None);
    assert_eq!(switch_target(None, None), None);
}

fn pump_until(workspace: &mut Workspace, cx: &mut App, done: impl Fn(&Workspace) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(workspace) {
        let events = workspace.owner.borrow_mut().poll();
        for event in events {
            assert!(!matches!(event, OwnerEvent::Fault { .. } | OwnerEvent::Rejected { .. }), "{event:?}");
            workspace.chat.catalog.observe(&event);
            workspace.catalog_navigation_event(&event, true, cx);
            workspace.observe_models(true);
            // Match the real pump's confirmed, visible selection, even after Close clears model_scope.
            let current = workspace.model_selection().cloned();
            workspace.models.owner_event(&event, current.as_ref());
            // The headless window has no reading-dialog admission.
            assert!(workspace.commands.owner_event(&event, None, false, cx).is_none());
            workspace.chat.handle_event(event);
            workspace.recheck_session_menu_selection();
            workspace.sync_selection_hold();
            workspace.dirty = true;
        }
        assert!(Instant::now() < deadline, "fixture receipt did not settle");
        thread::sleep(Duration::from_millis(1));
    }
}

fn release_peer(workspace: &Workspace, barrier: u64) {
    // Tests never rely on timing to keep an original flight pending.
    workspace.owner.borrow_mut().read(AgentMethod::Status, serde_json::Value::Null, 1_000_000 + barrier).unwrap();
}

fn settle_models(workspace: &mut Workspace, barrier: u64, cx: &mut App) {
    assert!(workspace.models.pending());
    release_peer(workspace, barrier);
    pump_until(workspace, cx, |workspace| !workspace.models.pending());
}

fn expect_projection(workspace: &mut Workspace, view: &Entity<MainView>, scope: &Selection,
    (can_mode, can_model, can_think): (bool, bool, bool), model: &str, thinking: &str, cx: &mut App,
) {
    let switches = workspace.chat.status_yolo();
    let can_switch = switches.is_some() && can_mode;
    assert_eq!(workspace.status_control_admission(&scope.route), (can_mode, can_model, can_think, can_switch));
    workspace.dirty = true;
    workspace.project_chat(view, &scope.route, cx);
    // set_session_controls returns false for the projection already published
    // on this route. The draft receipt below independently checks route adoption.
    assert!(view.read(cx).backend_draft_receipt(&scope.route, cx).is_some());
    assert!(!view.update(cx, |view, _| view.set_session_controls(&scope.route, SessionControls {
        project: scope.target.cwd.clone(), can_project: true, mode: Some(ConversationMode::Build), model: model.into(), thinking: thinking.into(),
        can_mode, can_model, can_think, yolo: switches, subagents: switches, can_yolo: can_switch, can_subagents: can_switch,
        revision: scope.revision, ..SessionControls::default()
    })));
}

fn request(scope: &Selection, control: SessionControl) -> SessionControlRequest {
    SessionControlRequest { route: scope.route.clone(), revision: scope.revision, mode: Some(ConversationMode::Build), yolo: None, subagents: None, control }
}

fn action(workspace: &mut Workspace, view: &Entity<MainView>, action: ModelAction,
    window: &mut Window, cx: &mut App,
) {
    let (_, controls) = workspace.models.controls().unwrap();
    let (token, ..) = controls.into_iter().find(|(_, candidate, _)| *candidate == action).unwrap();
    workspace.action(&WorkspaceRequest { revision: workspace.chat.selection_revision(), action: WorkspaceAction::Model(token, action) },
        view, window, cx);
}

fn with_status_peer(peer: &str, exercise: impl FnOnce(&mut Workspace, &Entity<MainView>, &Entity<InteractionPanel>,
    &mut Window, &mut App) + 'static,
) {
    let node = PathBuf::from(std::env::var_os("PION_WIRE_TEST_NODE").expect("explicit Node"));
    let root = std::env::temp_dir().join(format!("pion-status-picker-{}-{}", std::process::id(),
        SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos()));
    fs::create_dir(&root).unwrap();
    let entry = root.join("peer.cjs");
    fs::write(&entry, peer).unwrap();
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
            pump_until(&mut workspace, cx, |w| w.owner.borrow().state() == OwnerState::Ready);
            exercise(&mut workspace, &view, &panel, window, cx);
        }).unwrap();
        owner.borrow_mut().finish_blocking().unwrap();
        fs::remove_dir_all(root).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}

#[test]
#[ignore = "requires explicit PION_WIRE_TEST_NODE; uses a synthetic stdio peer, no SDK"]
fn sidebar_close_drains_folder_reversals_against_the_latest_receipt() {
    use crate::sidebar::organizer::SidebarPatch;
    let (framing, rest) = STATUS_PEER.split_once("const models =").unwrap();
    let (_, pump) = rest.split_once("for (;;) {").unwrap();
    let peer = [framing, r#"
const operations = [true, false];
let count = 0, held = false;
function request(frame) {
  if (frame.method === 'session.list') return reply(frame, []);
  const {args: {cwd, expectedRevision, change}, ...envelope} = frame.params;
  assert.equal(envelope.operation, 'sidebar.patch');
  assert.equal(expectedRevision, count);
  assert.equal(change.collapsed, operations[count++]);
  reply(frame, {...envelope, payload: {cwd, sessions: [],
    unsupported:['copy','fork','revert','rename','delete','migrate'],
    organization:{version:1,revision:count,sessions:[],
      folders:[{cwd,id:change.id,name:'Folder',collapsed:change.collapsed}]}}});
}
for (;;) {"#, pump].concat();
    with_status_peer(&peer, |workspace, _, _, _, cx| {
        for collapsed in [true, true, false] {
            workspace.save_sidebar_patch(SidebarPatch { cwd: "/fixture".into(),
                change: serde_json::json!({"type":"setFolderCollapsed","id":"abc","collapsed":collapsed}) });
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        if !workspace.begin_close(cx) {
            while !workspace.poll_sidebar_close(cx) {
                assert!(Instant::now() < deadline);
                thread::sleep(Duration::from_millis(1));
            }
        }
        assert_eq!(workspace.owner.borrow().state(), OwnerState::Closing);
    });
}

#[test]
#[ignore = "requires explicit PION_WIRE_TEST_NODE; uses a synthetic stdio peer, no SDK"]
fn sidebar_archive_keeps_the_active_draft_and_skips_organizer_navigation() {
    use crate::sidebar::organizer::{SessionMenuIntent, SessionMenuOperation};
    let (setup, rest) = STATUS_PEER.split_once("    case 'business.request':").unwrap();
    let (_, pump) = rest.split_once("for (;;) {").unwrap();
    let setup = setup.replace("case 'session.list': return reply(frame, []);", r#"
    case 'session.list': return reply(frame, count++ ? {cwd:params.cwd, sessions:[{path:'/row.jsonl',id:'row'}]} : []);"#);
    let peer = [setup.as_str(), r#"
    case 'business.request': {
      const {args:{cwd, change}, ...envelope} = params;
      assert.equal(envelope.operation, 'sidebar.patch');
      assert.equal(envelope.target, null);
      assert.deepEqual(change, {type:'archiveSession',path:'/row.jsonl',sessionId:'row'});
      ++count;
      return reply(frame, {...envelope, payload:{cwd,sessions:[],unsupported:['copy','fork','revert','rename','delete','migrate'],
        organization:{version:1,revision:1,folders:[],sessions:[{cwd,path:change.path,archived:true}]}}});
    }
    default: throw new Error(method);
  }
}
for (;;) {"#, pump].concat().replace("assert.equal(count, operations.length);", "assert.equal(count, 3);");
    with_status_peer(&peer, |workspace, view, _, window, cx| {
        pump_until(workspace, cx, |w| w.chat.listed());
        workspace.chat.select_draft(A).unwrap();
        pump_until(workspace, cx, |w| w.chat.draft_selection_ready() && w.chat.trusted() && w.chat.policy_ready());
        let active = workspace.chat.selection().unwrap().clone();
        workspace.chat.refresh_list().unwrap();
        pump_until(workspace, cx, |w| w.chat.registered_session_targets().next().is_some());
        let (route, target) = workspace.chat.registered_session_targets().next().unwrap();
        let intent = SessionMenuIntent { epoch: workspace.chat.epoch(), cwd: workspace.chat.cwd().into(),
            selection: None, route: route.into(), target: target.clone(),
            label: "归档目标".into(), operation: SessionMenuOperation::Archive, drop_target: None };
        workspace.start_session_menu(&intent, true, view, window, cx);
        assert!(!workspace.session_menu_pending());
        assert!(workspace.take_session_action(true).is_none());
        assert_eq!(workspace.chat.selection(), Some(&active));
        assert_eq!(workspace.notice, None);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !workspace.poll_sidebar_close(cx) { assert!(Instant::now() < deadline); }
    });
}

#[test]
#[ignore = "isolated Node stdio peer; no real SDK"]
fn cross_project_menu_waits_for_the_selected_worktrees_list_before_opening_once() {
    use crate::sidebar::organizer::{FolderTarget, RowOrganizerAction, SessionMenuIntent, SessionMenuOperation};
    let peer = STATUS_PEER.replace("case 'session.list': return reply(frame, []);", r#"
    case 'project.catalog': return reply(frame, {generation:params.generation, offset:0, nextOffset:null, items:[
      {kind:'project', cwd:'/other', name:'Other'}, {kind:'worktree', projectCwd:'/other', cwd:'/other', name:'main'},
      {kind:'session', cwd:'/other', path:'/row.jsonl', id:'row', label:'Row'}]});
    case 'session.list':
      if (params.cwd !== '/other') return reply(frame, []);
      held = () => reply(frame, {cwd:'/other', sessions:[{path:'/row.jsonl', id:'row'}]});
      return;
    case 'session.state': case 'session.history.page': return reply(frame, null);"#)
        .replace("assert.equal(count, operations.length);", "assert.equal(count, 0); assert(!started);");
    with_status_peer(&peer, |w, view, _, window, cx| {
        pump_until(w, cx, |w| w.chat.listed());
        w.chat.select_draft(A).unwrap();
        w.chat.catalog.refresh();
        w.chat.tick_catalog();
        pump_until(w, cx, |w| w.chat.draft_selection_ready() && w.chat.catalog.snapshot().is_some_and(|s| !s.projects.is_empty()));
        let source = w.chat.selection().unwrap();
        let row = &w.chat.catalog.snapshot().unwrap().projects[0].branches[0].sessions[0];
        let folder = FolderTarget { id: Some("docs".into()), label: "资料".into() };
        let intent = SessionMenuIntent { epoch: w.chat.epoch(), cwd: w.chat.cwd().into(),
            selection: Some((source.revision, source.target.clone())), route: row.route.clone(), target: row.target.clone(),
            label: row.label.clone(), operation: SessionMenuOperation::Organize(RowOrganizerAction::Move), drop_target: Some(folder.clone()) };
        w.start_session_menu(&intent, true, view, window, cx);
        assert!(w.take_session_action(true).is_none() && w.session_menu_pending());
        pump_until(w, cx, |w| w.chat.cwd() == "/other" && w.chat.draft_selection_ready());
        assert!(!w.chat.listed());
        assert!(w.take_session_action(true).is_none() && w.session_menu_pending(), "Select arrived before session.list");
        let generation = w.chat.catalog.generation();
        w.refresh_project_catalog();
        w.chat.tick_catalog();
        pump_until(w, cx, |w| w.chat.catalog.generation() > generation);
        assert!(w.session_menu_pending(), "same row survived an unrelated refresh");
        release_peer(w, 1);
        pump_until(w, cx, |w| w.chat.listed());
        assert_eq!(w.take_session_action(true), Some((RowOrganizerAction::Move, intent.label, Some(folder))));
        assert!(w.take_session_action(true).is_none() && !w.chat.advance_row_open());
    });
}

fn drain_handoff(w: &mut Workspace, view: &Entity<MainView>, window: &mut Window, cx: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while w.project_picker.pending() || w.workbench_destination_pending() || w.drafts.is_pending() {
        let events = w.owner.borrow_mut().poll();
        for event in events {
            w.workbench_owner_event(&event, view, window, cx);
            w.project_picker_event(&event, view, window, cx);
            if let Some(output) = w.drafts.handle_event(w.chat.epoch(), &event) {
                w.adopt_draft_event(output, view, window, true, cx);
            }
            w.chat.handle_event(event);
        }
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
#[ignore = "isolated Node stdio peer; no real SDK"]
fn project_delete_requires_review_and_leaves_other_selections_untouched() {
    use crate::sidebar::ProjectTarget;
    let peer = STATUS_PEER.replace("case 'session.list': return reply(frame, []);", r#"
    case 'session.list': return reply(frame, []);
    case 'session.state': return reply(frame, null);
    case 'project.delete':
      if (!count++) {
        assert.deepEqual(params,{cwd:'/other',projectCwd:'/other',branch:null,confirmed:false});
        return reply(frame,{reviewId:'once',archivedCount:2,items:[
          {kind:'project',name:'Other',cwd:'/other',projectCwd:'/other',selectable:true},
          {kind:'session',name:'Same',cwd:'/other',sessionPath:'/one',sessionId:'one'},
          {kind:'session',name:'Same',cwd:'/other',sessionPath:'/two',sessionId:'two'},
          {kind:'branch',name:'detached',cwd:'/other/topic',projectCwd:'/other',selectable:false}
        ]});
      }
      if (count === 3) {
        assert.deepEqual(params,{cwd:'/other/topic',projectCwd:'/other',branch:'topic',confirmed:false});
        return reply(frame,{reviewId:'partial',archivedCount:0,items:[
          {kind:'branch',name:'topic',cwd:'/other/topic',projectCwd:'/other',selectable:true},
          {kind:'session',name:'Keep',cwd:'/other/topic',sessionPath:'/three',sessionId:'three'}
        ]});
      }
      if (count === 4) {
        assert.deepEqual(params,{confirmed:true,reviewId:'partial',selected:[0,1]});
        return reply(frame,{reviewId:'partial',done:[],removed:['/other/topic'],reason:'branchKept'});
      }
      assert.deepEqual(params,{confirmed:true,reviewId:'once',selected:[0,2]});
      return reply(frame,{reviewId:'once',done:[2,0],removed:[],reason:''});
    case 'project.remove':
      count++;
      assert.deepEqual(Object.keys(params),['cwd']);
      return reply(frame,{saved:true,cwd:params.cwd});"#)
        .replace("assert(held);", "if (params?.startupProject) return reply(frame,{startupCwd:'/next'}); assert(held);")
        .replace("assert.equal(count, operations.length);", "assert.equal(count, 5); assert(!started);");
    with_status_peer(&peer, |w, view, _, window, cx| {
        pump_until(w, cx, |w| w.chat.listed());
        w.chat.select_draft(A).unwrap();
        pump_until(w, cx, |w| w.chat.draft_selection_ready());
        let source = w.chat.selection().unwrap().clone();
        w.review_project_deletion(&ProjectTarget { project_cwd: "/other".into(), cwd: "/other".into(), branch: None });
        drain_handoff(w, view, window, cx);
        let review = w.project_picker.deletion.as_mut().unwrap();
        assert!(review.selected.is_empty());
        assert_eq!(review.archived_count, 2);
        for index in [0, 1, 2, 1, 3] { review.toggle(index); }
        assert!(review.keeps_worktree());
        w.confirm_project_removal(None, view, window, cx);
        assert!(!w.project_picker.pending());
        let review = w.project_picker.deletion.as_mut().unwrap();
        review.confirming = true;
        review.toggle(1);
        w.confirm_project_removal(None, view, window, cx);
        assert!(w.project_picker.pending());
        drain_handoff(w, view, window, cx);
        assert!(std::mem::take(&mut w.project_picker.action_done));
        assert_eq!(w.chat.selection(), Some(&source));
        assert!(w.project_picker.deletion.is_none());

        w.review_project_deletion(&ProjectTarget {
            project_cwd: "/other".into(), cwd: "/other/topic".into(), branch: Some("topic".into()),
        });
        drain_handoff(w, view, window, cx);
        let review = w.project_picker.deletion.as_mut().unwrap();
        review.toggle(0);
        review.toggle(1);
        review.confirming = true;
        w.confirm_project_removal(None, view, window, cx);
        drain_handoff(w, view, window, cx);
        let result = w.project_picker.deletion.as_ref().unwrap();
        assert_eq!(result.outcome(0), Some("已移除工作树"));
        assert_eq!(result.outcome(1), Some("未确认删除"));
        assert!(w.project_picker.notice.unwrap().contains("本地分支"));
        assert_eq!(w.chat.selection(), Some(&source));
        w.confirm_project_removal(None, view, window, cx);
        assert!(!w.project_picker.pending() && !w.project_picker.action_done);
        w.project_picker.deletion = None;
        w.confirm_project_removal(Some(&source.target.cwd), view, window, cx);
        drain_handoff(w, view, window, cx);
        pump_until(w, cx, |w| w.chat.cwd() == "/next" && w.chat.listed());
        assert!(w.chat.selection().is_none() && w.project_picker.action_done);
    });
}

#[test]
#[ignore = "isolated Node stdio peer; no real SDK"]
fn project_delete_of_only_the_current_session_starts_a_new_draft_in_the_same_directory() {
    use crate::sidebar::ProjectTarget;
    let peer = STATUS_PEER.replace("case 'session.list': return reply(frame, []);", r#"
    case 'session.list':
      return reply(frame, {cwd:params.cwd, sessions:count === 2 ? [] : [{path:params.cwd + '/ordinary.jsonl', id:'ordinary'}]});
    case 'session.state': case 'session.history.page': case 'session.history.index': return reply(frame, null);
    case 'project.delete':
      if (!count++) {
        assert.equal(params.confirmed, false);
        const cwd = params.cwd;
        return reply(frame,{reviewId:'local',archivedCount:1,items:[
          {kind:'project',name:'Current',cwd,projectCwd:cwd,selectable:true},
          {kind:'session',name:'Ordinary',cwd,sessionPath:cwd + '/ordinary.jsonl',sessionId:'ordinary'}
        ]});
      }
      assert.deepEqual(params,{confirmed:true,reviewId:'local',selected:[1]});
      return reply(frame,{reviewId:'local',done:[1],removed:[],reason:''});"#)
        .replace("assert.equal(count, operations.length);", "assert.equal(count, 2); assert(started);");
    with_status_peer(&peer, |w, view, _, window, cx| {
        pump_until(w, cx, |w| w.chat.can_resume());
        let source = w.chat.selection().unwrap().clone();
        let cwd = source.target.cwd.clone();
        w.drafts.set_selection(Some(&source)).unwrap();
        view.update(cx, |v, cx| v.set_chat_context(false, &source.route, CHAT_TAB, window, cx));
        w.review_project_deletion(&ProjectTarget { project_cwd: cwd.clone(), cwd: cwd.clone(), branch: None });
        drain_handoff(w, view, window, cx);
        let review = w.project_picker.deletion.as_mut().unwrap();
        review.toggle(1);
        review.confirming = true;
        w.confirm_project_removal(None, view, window, cx);
        drain_handoff(w, view, window, cx);
        assert!(w.project_picker.action_done, "{:?}", w.project_picker.notice);
        let next = w.chat.selection().unwrap();
        assert_eq!(next.target.cwd, cwd);
        assert!(next.route.starts_with("local-draft:") && next.revision > source.revision);
        pump_until(w, cx, |w| w.chat.trusted() && w.chat.catalog.session(&source.target).is_none());
        assert!(w.chat.advance_draft_start());
        pump_until(w, cx, |w| w.chat.prepared_backend_id() == Some("backend-a"));
    });
}

#[test]
#[ignore = "isolated Node stdio peer; no real SDK"]
fn delete_takes_only_the_confirmed_empty_draft_and_prepares_it_before_send() {
    let (framing, _) = STATUS_PEER.split_once("const models =").unwrap();
    let (requests, _) = WARM_PEER.split_once("    case 'business.request':").unwrap();
    let (_, shutdown) = STATUS_PEER.split_once("for (;;) {").unwrap();
    let peer = [framing, requests, r#"
    case 'business.request': {
      const {args, ...envelope} = params;
      assert.deepEqual(envelope.target, scope);
      assert.equal(envelope.operation, operations[count++]);
      const {target, effectId, draftRevision, viewEpoch, appliedReceipt} = args;
      assert.equal(effectId, 'deleted');
      if (envelope.operation === 'effect.take') {
        assert.deepEqual(target, {cwd:scope.cwd, sessionPath:null, sessionId:null, selectionRevision:scope.selectionRevision+1});
        scope = target;
        return reply(frame, {...envelope, payload:{phase:'taken',kind:'new-draft',target,effectId,
          draftRevision,viewEpoch,text:'',attachments:[]}});
      }
      assert.equal(appliedReceipt, draftRevision+1);
      return reply(frame, {...envelope, payload:{phase:'acknowledged',target,effectId,appliedReceipt}});
    }
    case 'conversation.start':
      assert.deepEqual(params.target, scope);
      assert.equal(operations[count++], 'start');
      return reply(frame, {phase:'accepted',target:scope,info:{sessionFile:'/fresh.jsonl',sessionId:'fresh',
        isStreaming:false,isCompacting:false,messageCount:0,pendingMessageCount:0,
        liveState:{cwd:scope.cwd,sessionPath:'/fresh.jsonl',backendId:'fresh',revision:0}}});
    default: throw new Error(method);
  }
}
const operations = ['effect.take','effect.ack','start'];
let count = 0, held = false;
for (;;) {"#, shutdown].concat();
    with_status_peer(&peer, |w, view, _, window, cx| {
        pump_until(w, cx, |w| w.chat.can_resume());
        w.mount_workbench(window, cx);
        let source = w.chat.selection().unwrap().clone();
        w.drafts.set_selection(Some(&source)).unwrap();
        view.update(cx, |v, cx| v.set_chat_context(false, &source.route, CHAT_TAB, window, cx));
        let mut reply = serde_json::json!({"target":source.target.wire(source.revision),"payload":{
            "phase":"accepted","operation":"delete","displayCurrent":true,"selectionEpoch":8,"selectionIntent":source.revision,
            "effect":{"effectId":"deleted","kind":"new-draft","adoptedTarget":{"cwd":source.target.cwd,
                "sessionPath":null,"sessionId":null,"selectionRevision":source.revision+1}}}});
        reply["payload"]["displayCurrent"] = false.into();
        assert!(!w.take_after_delete(&reply, view, window, cx));
        reply["payload"]["displayCurrent"] = true.into();
        assert!(w.chat.catalog.session(&source.target).is_some());
        let mut replaced = reply["target"].clone();
        replaced["sessionId"] = "other".into();
        w.chat.retire_deleted_row(&replaced);
        assert!(w.chat.catalog.session(&source.target).is_some());
        w.chat.retire_deleted_row(&reply["target"]);
        assert!(w.chat.catalog.session(&source.target).is_none());
        assert!(w.take_after_delete(&reply, view, window, cx));
        w.retire_workbench_navigation();
        drain_handoff(w, view, window, cx);
        let next = w.chat.selection().unwrap().clone();
        assert!(next.route.starts_with("local-draft:"));
        assert!(next.target.session_path.is_none() && w.drafts.editor_ready(&next));
        assert_eq!(next.revision, source.revision + 1);
        assert_eq!(w.notice, None);
        pump_until(w, cx, |w| w.chat.trusted());
        assert!(w.chat.advance_draft_start());
        pump_until(w, cx, |w| w.chat.prepared_backend_id() == Some("fresh"));
    });
}

#[test]
#[ignore = "isolated Node stdio peer; no real SDK"]
fn migration_takes_and_acknowledges_in_chat_without_an_organizer_page() {
    let (framing, _) = STATUS_PEER.split_once("const models =").unwrap();
    let (requests, _) = WARM_PEER.split_once("    case 'business.request':").unwrap();
    let (_, shutdown) = STATUS_PEER.split_once("for (;;) {").unwrap();
    let peer = [framing, requests, r#"
    case 'drafts.load': {
      assert.deepEqual(params.target, scope);
      const returning = scope.cwd === original;
      return reply(frame, {...params, revision:returning ? 4 : 0, present:returning,
        text:returning ? '原项目的草稿' : '', attachments:[], references:[]});
    }
    case 'business.request': {
      const {args, ...envelope} = params;
      assert.deepEqual(envelope.target, scope);
      assert.equal(envelope.domain, 'sessions');
      const operation = operations[count++];
      assert.equal(envelope.operation, operation);
      const send = payload => reply(frame, {...envelope, payload});
      original ??= scope.cwd;
      const cwd = scope.cwd === original ? '/next' : original, selectionEpoch = 8, selectionIntent = scope.selectionRevision;
      if (operation === 'snapshot') return send({cwd:scope.cwd, destinations:[{cwd, title:'Next'}],
        organization:{version:1,revision:0,folders:[],sessions:[]}, mutations:['migrate'],
        unsupported:['copy','fork','revert','rename','delete'],
        sessions:[{cwd:scope.cwd,path:scope.sessionPath,id:'warm'}]});
      if (operation === 'migrate') {
        assert.deepEqual(args, {selectionEpoch, selectionIntent, confirmed:true, destinationCwd:cwd});
        moved = {cwd, sessionPath:`${cwd}/warm.jsonl`, sessionId:'warm', selectionRevision:selectionIntent+1};
        return send({operation, selectionEpoch, selectionIntent, phase:'accepted', displayCurrent:true,
          effect:{effectId:'move', adoptedTarget:moved}});
      }
      assert.deepEqual(args.target, moved);
      assert.equal(args.effectId, 'move');
      const {viewEpoch, draftRevision, effectId, target, appliedReceipt} = args;
      if (operation === 'effect.take') {
        assert(args.rootEmpty);
        scope = moved;
        return send({phase:'taken', effectId, target, viewEpoch, draftRevision, text:'', attachments:[]});
      }
      assert.equal(appliedReceipt, draftRevision+1);
      return send({phase:'acknowledged', target, effectId, appliedReceipt});
    }
    default: throw new Error(method);
  }
}
const move = ['snapshot', 'migrate', 'effect.take', 'effect.ack'];
const operations = [...move, ...move];
let count = 0, held = false, moved, original;
for (;;) {"#, shutdown].concat();
    with_status_peer(&peer, |w, view, _, window, cx| {
        pump_until(w, cx, |w| w.chat.can_resume());
        w.mount_workbench(window, cx);
        let original = w.chat.selection().unwrap().clone();
        w.drafts.set_selection(Some(&original)).unwrap();
        view.update(cx, |v, cx| v.set_chat_context(false, &original.route, CHAT_TAB, window, cx));
        for (cwd, text) in [("/next", ""), (original.target.cwd.as_str(), "原项目的草稿")] {
            let source = w.chat.selection().unwrap().clone();
            w.project_picker.composer = Some(w.workbench_scope(true));
            w.project_reload();
            drain_handoff(w, view, window, cx);
            assert!(w.project_has(cwd));
            w.migrate_session(cwd, view, window, cx);
            drain_handoff(w, view, window, cx);
            assert_eq!(w.project_picker.notice, None);
            assert_eq!(w.notice, None);
            assert!(std::mem::take(&mut w.project_picker.committed));
            assert!(w.drafts.can_stage_destination(&source));
            assert!(view.read(cx).backend_draft_receipt(&source.route, cx).is_none());
            let next = w.chat.selection().unwrap().clone();
            assert_eq!(next.target.cwd, cwd);
            assert_eq!(next.target.session_path.unwrap(), format!("{cwd}/warm.jsonl"));
            view.update(cx, |v, cx| v.set_chat_context(false, &next.route, CHAT_TAB, window, cx));
            assert!(w.draft_cycle(view, window, cx, true));
            drain_handoff(w, view, window, cx);
            assert_eq!(view.read(cx).backend_draft_receipt(&next.route, cx).unwrap().text, text);
            assert_eq!(w.notice, None);
        }
        assert_eq!(w.chat.selection().unwrap().target, original.target);
    });
}

#[test]
#[ignore = "isolated Node stdio peer; no real SDK"]
fn cross_project_draft_start_upgrades_an_open_picker_before_the_first_send() {
    use crate::sidebar::CreateKind;
    use pion_native_dev::conversation_state::ConversationTarget;
    let peer = STATUS_PEER.replace("['snapshot', 'setModel', 'snapshot', 'snapshot']", "['snapshot', 'setModel']")
        .replace("assert.equal(envelope.domain, 'models');", r#"
          assert.equal(envelope.domain, 'models');
          assert.equal(envelope.target.cwd, '/next');
          if (!started) {
            assert.equal(envelope.operation, 'snapshot');
            held = () => reply(frame, {...envelope, payload:{availability:'unavailable', backendId:null,
              catalogAvailability:'available', catalog:{source:'fixed-sdk-builtin-and-models-json',models},
              models:[], selected:null, thinking:null, thinkingLevels:[],
              pagination:{snapshotId:'cold',provider:null,providerOffset:0,modelOffset:0,modelTotal:2,
                runtimeModelTotal:0,catalogModelTotal:2,subagentModelTotal:0,pageSize:2}}});
            return;
          }"#);
    with_status_peer(&peer, |w, view, _, window, cx| {
        w.chat.select_draft(A).unwrap();
        pump_until(w, cx, |w| w.chat.draft_selection_ready() && w.chat.trusted());
        let source = w.chat.selection().unwrap().clone();
        let next = Selection { route: B.into(), revision: source.revision + 1, target: ConversationTarget::new_session("/next".into()) };
        assert!(w.chat.reserve_workbench_selection(&source, next.revision));
        w.adopt_project_selection(&source, next.clone(), Some(CreateKind::Session), cx).unwrap();
        view.update(cx, |v, cx| v.set_chat_context(false, B, CHAT_TAB, window, cx));
        assert!(!w.chat.advance_draft_start());
        w.handle_session_control(&request(&next, SessionControl::Model), view, window, cx);
        let opening = w.models.search().unwrap();
        pump_until(w, cx, |w| w.chat.trusted() && w.chat.policy_ready());
        assert!(w.chat.advance_draft_start());
        pump_until(w, cx, |w| w.chat.prepared_backend_id().is_some());
        w.advance_models(true, false);
        settle_models(w, 1, cx); // The late cold read cannot replace the new runtime.
        assert!(w.advance_models(true, false));
        settle_models(w, 2, cx);
        assert_eq!(w.models.search(), Some(opening));
        assert_eq!(w.model_action_selection(), Some(&next));
        action(w, view, ModelAction::Choose(1), window, cx);
        settle_models(w, 3, cx);
        assert_eq!(w.status_captions(&next).0, "p/two · api");
        assert!(!w.chat.advance_draft_start());
    });
}

#[test]
#[ignore = "isolated Node stdio peer; no real SDK"]
fn failed_draft_start_can_reopen_the_same_editor_without_sending() {
    let peer = STATUS_PEER.replace("assert(!started);", r#"
        if (!scope) {
          scope = params.target;
          return reply(frame, {phase:'not-sent', target:scope, errorCode:'preparation-failed'});
        }
        assert.deepEqual(params.target, scope);
        assert(!started);"#)
        .replace("assert.equal(count, operations.length);", "assert(started); assert.equal(count, 0);");
    with_status_peer(&peer, |w, view, _, window, cx| {
        w.chat.select_draft(A).unwrap();
        pump_until(w, cx, |w| w.chat.draft_selection_ready() && w.chat.trusted());
        let selection = w.chat.selection().unwrap().clone();
        let empty = view.read(cx).backend_draft_receipt(A, cx).unwrap();
        let draft = view.update(cx, |v, cx| v.restore_backend_draft(A, &empty, "保留原稿", &Default::default(), window, cx)).unwrap();
        w.select(Some(A), cx);
        assert!(w.chat.advance_draft_start());
        pump_until(w, cx, |w| w.chat.can_retry_draft_start());
        assert!(!w.chat.advance_draft_start());
        w.action(&WorkspaceRequest { revision: selection.revision, action: WorkspaceAction::RetryDraftStart }, view, window, cx);
        assert!(w.chat.advance_draft_start());
        pump_until(w, cx, |w| w.chat.prepared_backend_id() == Some("backend-a"));
        assert_eq!(w.chat.selection(), Some(&selection));
        assert_eq!(view.read(cx).backend_draft_receipt(A, cx), Some(draft));
        assert!(!w.chat.can_retry_draft_start() && !w.chat.advance_draft_start());
    });
}

#[test]
#[ignore = "isolated Node stdio peer; no real SDK"]
fn home_prepares_empty_project_once_and_adopts_start_controls() {
    let peer = STATUS_PEER.replace("assert.equal(count, operations.length);", "assert(started); assert.equal(count, 0);")
        .replace("info: { sessionFile,", "info: { yolo:false,subagentsEnabled:false,nativeControls: {active:true,mode:'build',selected:models[0],levels:['off','high'],thinking:'off'}, sessionFile,");
    with_status_peer(&peer, |workspace, view, _, window, cx| {
        pump_until(workspace, cx, |w| w.chat.listed());
        assert!(workspace.chat.selection().is_none());
        workspace.prepare_home(cx);
        let selection = workspace.chat.selection().unwrap().clone();
        assert!(selection.target.session_path.is_none());
        view.update(cx, |view, cx| view.set_chat_context(false, &selection.route, CHAT_TAB, window, cx));
        pump_until(workspace, cx, |w| w.chat.draft_selection_ready() && w.chat.trusted() && w.chat.policy_ready());
        workspace.prepare_home(cx);
        workspace.project_picker.handoff = Some((selection.revision, None, "previous".into(), "high".into()));
        assert_eq!(workspace.status_captions(&selection), ("previous".into(), "high".into()));
        assert!(workspace.chat.advance_draft_start());
        pump_until(workspace, cx, |w| w.chat.prepared_backend_id() == Some("backend-a"));
        workspace.prepare_home(cx);
        assert!(!workspace.chat.advance_draft_start());
        assert_eq!(workspace.chat.selection(), Some(&selection));
        assert_eq!(workspace.chat.current_yolo(), Some(false));
        assert!(workspace.chat.can_toggle_subagents());
        expect_projection(workspace, view, &selection, (true, true, true), "p/one · api", "off", cx);
        workspace.handle_session_control(&request(&selection, SessionControl::Plan), view, window, cx);
        assert_eq!(workspace.chat.current_mode(), Some(ConversationMode::Plan));
        assert!(workspace.status_control_admission(&selection.route).3);
        assert!(!workspace.chat.can_toggle_subagents());
        workspace.chat.select_draft(B).unwrap();
        pump_until(workspace, cx, |w| w.chat.draft_selection_ready());
        assert!(workspace.chat.current_yolo().is_none() && !workspace.chat.can_toggle_subagents());
    });
}

#[test]
#[ignore = "requires explicit PION_WIRE_TEST_NODE; uses a synthetic stdio peer, no SDK"]
fn workspace_status_pages_share_pending_reads_and_keep_writes_single() {
    with_status_peer(STATUS_PEER, |workspace, view, panel, window, cx| {
        workspace.chat.select_draft(A).unwrap();
        pump_until(workspace, cx, |w| w.chat.draft_selection_ready() && w.chat.trusted() && w.chat.policy_ready());
        let a = workspace.chat.selection().unwrap().clone();
        workspace.drafts.set_selection(Some(&a)).unwrap();
        expect_projection(workspace, view, &a, (true, true, true), "", "", cx);
        let empty = view.read(cx).backend_draft_receipt(A, cx).unwrap();
        let draft = view.update(cx, |view, cx| view.restore_backend_draft(
            A, &empty, "保留的原稿", &crate::draft_media::DraftMedia::default(), window, cx)).unwrap();
        let model = request(&a, SessionControl::Model);
        let thinking = request(&a, SessionControl::Thinking);
        let plan = request(&a, SessionControl::Plan);
        // Explicit New still starts; opening the picker has no such side effect.
        workspace.chat.select_new_draft(A).unwrap();
        assert!(workspace.chat.advance_draft_start());
        pump_until(workspace, cx, |w| w.chat.prepared_backend_id() == Some("backend-a"));
        // Headless windows report Hidden; exercise the path after the visibility gate.
        workspace.handle_session_control(&model, view, window, cx);
        assert!(!workspace.chat.advance_draft_start() && workspace.models.pending());
        expect_projection(workspace, view, &a, (true, true, true), "", "", cx);

        let ticket = workspace.chat.tickets().get();
        let read_opening = workspace.models.search().unwrap();
        workspace.handle_session_control(&model, view, window, cx);
        assert_eq!(workspace.models.search(), Some(read_opening));
        view.update(cx, |main, cx| main.toggle_queue(window, cx));
        workspace.handle_session_control(&thinking, view, window, cx);
        workspace.project_chat(&view, A, cx);
        assert_eq!(panel.read(cx).model_search(A).unwrap().kind, ModelSearchKind::Thinking);
        workspace.handle_session_control(&model, view, window, cx);
        workspace.project_chat(&view, A, cx);
        assert_eq!(panel.read(cx).model_search(A).unwrap().kind, ModelSearchKind::Model);
        assert!(workspace.models.pending());
        assert_eq!(workspace.chat.tickets().get(), ticket);
        assert_eq!(workspace.chat.current_mode(), Some(ConversationMode::Build));

        settle_models(workspace, 1, cx);
        expect_projection(workspace, view, &a, (true, true, true), "p/one · api", "off", cx);
        // Explicit choice writes now. The already visible picker survives
        // focus loss; switching pages leaves the original wire flight alone.
        let displayed = |workspace: &Workspace| workspace.models.controls().unwrap().1.into_iter()
            .map(|(_, action, label)| (action, label)).collect::<Vec<_>>();
        action(workspace, view, ModelAction::Choose(1), window, cx);
        assert!(workspace.models.pending() && workspace.models.choices_enabled());
        workspace.handle_session_control(&plan, view, window, cx);
        assert_eq!(workspace.chat.current_mode(), Some(ConversationMode::Build));
        assert!(workspace.model_action_selection().is_some());
        let opening = workspace.models.search();
        workspace.observe_model_visibility(true); // Still visible in the inactive headless window.
        assert_eq!(workspace.models.search(), opening);
        assert!(workspace.models.pending());
        let ticket = workspace.chat.tickets().get();
        workspace.handle_session_control(&thinking, view, window, cx);
        expect_projection(workspace, view, &a, (false, true, true), "p/one · api", "off", cx);
        let scale = workspace.models.thinking_scale().unwrap();
        workspace.action(&WorkspaceRequest { revision: a.revision,
            action: WorkspaceAction::Model(scale.token, ModelAction::Choose(1)) }, view, window, cx);
        assert!(workspace.models.pending());
        assert_eq!(workspace.models.thinking_scale().unwrap().desired, Some(1));
        assert_eq!(workspace.chat.tickets().get(), ticket);
        view.update(cx, |main, cx| main.toggle_queue(window, cx));
        workspace.handle_session_control(&model, view, window, cx);
        // A click carrying the old thinking token must not be reinterpreted as a model click.
        workspace.action(&WorkspaceRequest { revision: a.revision,
            action: WorkspaceAction::Model(scale.token, ModelAction::Choose(1)) }, view, window, cx);
        workspace.handle_session_control(&thinking, view, window, cx);
        let reopened = workspace.models.thinking_scale().unwrap();
        assert_ne!(reopened.token, scale.token);
        assert_eq!(reopened.desired, Some(1));
        workspace.handle_session_control(&thinking, view, window, cx);
        let same_page = workspace.models.thinking_scale().unwrap();
        assert_eq!((same_page.token, same_page.desired), (reopened.token, Some(1)));

        // Fold with Model's current Close token. Reopening should retain
        // the sent setModel, but discard the unsent Thinking choice.
        workspace.handle_session_control(&model, view, window, cx);
        action(workspace, view, ModelAction::Close, window, cx);
        workspace.project_chat(view, A, cx);
        assert!(workspace.models.apply_pending());
        assert!(workspace.models.controls().is_none());
        assert!(panel.read(cx).model_search(A).is_none());
        workspace.handle_session_control(&thinking, view, window, cx);
        assert!(workspace.models.apply_pending());
        assert_eq!(workspace.models.thinking_scale().unwrap().desired, None);
        assert_eq!(workspace.chat.tickets().get(), ticket);

        settle_models(workspace, 2, cx);
        assert!(!workspace.advance_models(true, false));
        assert_eq!(workspace.chat.tickets().get(), ticket);
        expect_projection(workspace, view, &a, (true, true, true), "p/two · api", "off", cx);
        assert_eq!(panel.read(cx).model_search(A).unwrap().kind, ModelSearchKind::Thinking);
        assert!(workspace.models.completed_search().is_none());
        assert_eq!(view.read(cx).backend_draft_receipt(A, cx), Some(draft.clone()));

        // Refresh belongs to the model page. Both pages share its outstanding read.
        assert!(!displayed(workspace).iter().any(|(action, _)| *action == ModelAction::Refresh));
        workspace.handle_session_control(&model, view, window, cx);
        action(workspace, view, ModelAction::Refresh, window, cx);
        let ticket = workspace.chat.tickets().get();
        workspace.handle_session_control(&thinking, view, window, cx);
        assert!(workspace.models.pending() && workspace.models.thinking_scale().is_some());
        workspace.handle_session_control(&model, view, window, cx);
        assert_eq!(workspace.chat.tickets().get(), ticket);
        let pending_refresh = displayed(workspace);
        assert!(pending_refresh.iter().map(|(action, _)| *action)
            .eq([ModelAction::Close, ModelAction::Refresh, ModelAction::Choose(0), ModelAction::Current(1)]));
        assert!(workspace.model_action_selection().is_some());
        settle_models(workspace, 3, cx);
        workspace.project_chat(&view, A, cx);
        let search = panel.read(cx).model_search(A).unwrap();
        assert_eq!(search.kind, ModelSearchKind::Model);
        assert_eq!(workspace.models.controls().unwrap().0, "选择会话模型\n模型元数据读取失败，请重试。");
        assert_eq!(displayed(workspace), pending_refresh);
        assert!(workspace.model_action_selection().is_some());
        assert!(workspace.models.choices_enabled()); // No prerequisite Refresh after failure.
        assert_eq!(workspace.chat.selection(), Some(&a));
        assert_eq!(view.read(cx).backend_draft_receipt(A, cx), Some(draft.clone()));

        // The peer holds A's genuine fourth model request while B confirms
        // its own Select. B's first click adopts its page immediately.
        action(workspace, view, ModelAction::Refresh, window, cx);
        assert!(workspace.models.pending());
        workspace.chat.select_draft(B).unwrap();
        let b = workspace.chat.selection().unwrap().clone();
        view.update(cx, |view, cx| view.set_chat_context(false, B, CHAT_TAB, window, cx));
        assert_eq!(workspace.status_control_admission(B), (false, false, false, false));
        pump_until(workspace, cx, |w| w.chat.draft_selection_ready());
        workspace.drafts.set_selection(Some(&b)).unwrap();
        expect_projection(workspace, view, &b, (true, true, true), "", "", cx);
        workspace.handle_session_control(&model, view, window, cx); // Retired A receipt.
        let mut stale_b = request(&b, SessionControl::Model);
        stale_b.revision = a.revision;
        workspace.handle_session_control(&stale_b, view, window, cx);
        assert!(workspace.models.search().is_none());
        workspace.handle_session_control(&request(&b, SessionControl::Model), view, window, cx);
        workspace.project_chat(view, B, cx);
        let opening = panel.read(cx).model_search(B).unwrap();
        assert_eq!(opening.kind, ModelSearchKind::Model);
        assert_eq!(workspace.model_scope.as_ref(), Some(&b));
        assert!(!workspace.chat.advance_draft_start());
        assert!(!workspace.advance_models(true, false));
        let loading_b = displayed(workspace);
        assert_eq!(loading_b.len(), 2); // Close and Refresh, no borrowed A rows.
        assert!(workspace.models.pending());

        settle_models(workspace, 4, cx);
        assert_eq!(workspace.models.search(), Some(opening));
        assert_eq!(displayed(workspace), loading_b);
        assert_eq!(workspace.model_scope.as_ref(), Some(&b));
        assert!(!workspace.chat.advance_draft_start());
        assert!(workspace.model_runtime_status(&b).is_none());
        assert_eq!(workspace.chat.selection(), Some(&b));
        assert_eq!(workspace.drafts.sources().iter().find(|s| s.route == A), Some(&a));
        assert_eq!(view.read(cx).backend_draft_receipt(A, cx), Some(draft));
    });
}

fn model_names(workspace: &Workspace) -> Vec<String> {
    workspace.models.controls().unwrap().1.into_iter().filter_map(|(_, action, label)| {
        matches!(action, ModelAction::Choose(_) | ModelAction::Current(_))
            .then(|| label.split_once('\0').unwrap().0.to_owned())
    }).collect()
}

// Reuse the stdio framing. The peer traces one explicit Resume, live
// setters, a recovery lease on a draft, and cold catalog reads.
const WARM_PEER: &str = r#"
const one = { provider: 'p', id: 'one', transport: 'api', visible: true };
const two = { ...one, id: 'two' };
const three = { ...one, id: 'three' };
const four = { ...one, id: 'four' };
const modelRequests = [
  ['cold-saved', 'snapshot'], ['idle-debug', 'snapshot'], ['thinking', 'snapshot'],
  ['thinking', 'setThinking'], ['thinking', 'pageSnapshot'], ['stream-model', 'setModel'],
  ['old-a', 'snapshot'], ['recover', 'snapshot'], ['recover', 'setModel'], ['cold-draft', 'snapshot'],
];
let scope, debug, permission, model;
let states = 0, calls = 0, resumes = 0, diagnostics = 0, resolutions = 0;
let selected = two, thinking = 'off';
function info(streaming) {
  const liveState = { backendId: 'warm-backend', cwd: scope.cwd, sessionPath: scope.sessionPath,
    revision: states, events: [] };
  return { sessionFile: scope.sessionPath, sessionId: 'warm', messageCount: 0, pendingMessageCount: streaming ? 1 : 0,
    isStreaming: streaming, isCompacting: streaming, liveState,
    subagentsEnabled: true,
    nativeControls: { active: true, mode: 'build', selected: one, thinking, levels: ['off', 'high'],
      capacity: 1000, metrics: { backendId: liveState.backendId, cwd: scope.cwd, sessionPath: scope.sessionPath,
        sessionId: 'warm', sample: states, used: 800 } },
    queuedMessages: { queueScope: liveState, steering: [], followUp: [], nativeFollowUpCount: 0 } };
}
function request(frame) {
  const { method, params } = frame;
  switch (method) {
    case 'session.list': return reply(frame, { cwd: params.cwd, sessions: [{ path: `${params.cwd}/warm.jsonl`, id: 'warm' }] });
    case 'conversation.select':
      scope = params.target;
      return reply(frame, { phase: 'accepted', target: scope });
    case 'session.history.page':
    case 'session.history.index':
      return write({ kind: 'response', id: frame.id, ok: false, error: 'fixture has no history' });
    case 'session.state':
      ++states;
      return reply(frame, resumes ? info(true) : null);
    case 'conversation.resume':
      assert.equal(++resumes, 1);
      assert.equal(calls, 1, 'only the explicit row click resumes');
      assert.deepEqual(params.target, scope);
      return reply(frame, { phase: 'accepted', target: scope, info: info(true) });
    case 'project.trust.get': return reply(frame, { cwd: params.cwd, decision: 'trusted', requiresTrust: false, source: 'not-required' });
    case 'permission.policy.get': {
      const rules = Object.fromEntries(['read', 'write', 'shell', 'network', 'external'].map(key => [key, 'ask']));
      return reply(frame, { cwd: params.cwd, source: 'default', rules });
    }
    case 'permission.resolve':
      assert.equal(++resolutions, 1);
      assert.deepEqual(params, { requestId: 'fixture-permission', resolution: 'deny' });
      permission = () => reply(frame, { resolved: true });
      return;
    case 'business.request': {
      const { args, ...envelope } = params;
      assert.deepEqual(envelope.target, scope);
      if (envelope.domain === 'capabilities' && envelope.operation === 'mode.get') {
        return reply(frame, { ...envelope, payload: { active: true, backendId: 'warm-backend', mode: 'build', yolo: false } });
      }
      if (envelope.domain === 'commands' && envelope.operation === 'diagnostics') {
        assert(!debug);
        assert(++diagnostics <= 2);
        assert.notEqual(scope.sessionPath, null);
        debug = () => reply(frame, { ...envelope, payload: { activity: 'idle', recent: [] } });
        return;
      }
      assert.equal(envelope.domain, 'models');
      assert(!model, 'a new model request must wait for the real slot');
      const [name, operation] = modelRequests[calls++];
      assert.equal(envelope.operation, operation);
      assert.equal(scope.sessionPath === null, calls >= 8);
      const cold = name.startsWith('cold');
      const recovered = name === 'recover';
      const backendId = cold ? null : recovered ? 'recovery-backend' : 'warm-backend';
      const offset = operation === 'pageSnapshot' ? 1 : 0;
      if (operation === 'setThinking') {
        assert.deepEqual(args, { backendId, level: 'high' });
        thinking = 'high';
        write({ kind: 'event', sequence: 1, channel: 'pion:agent-event', value: {
          type: 'entry_appended', entry: { type: 'thinking_level_change' },
          _pionLive: { ...info(true).liveState, revision: states + 1 }
        } });
      } else if (operation === 'setModel') {
        assert.deepEqual(args, { backendId, provider: 'p', id: recovered ? 'three' : 'one', transport: 'api' });
        assert(debug, 'a held read command must not gate a setter');
        if (!recovered) assert(permission, 'the permission response is still in flight');
        selected = recovered ? three : one;
      } else {
        assert.deepEqual(args, offset === 0 ? {} : { snapshotId: name, provider: null, providerOffset: 0, modelOffset: offset });
      }
      const pageSize = name === 'thinking' ? 1 : 2;
      const rows = cold ? [] : recovered ? [three, four] : [one, two];
      const catalog = cold ? { source: 'fixed-sdk-builtin-and-models-json', models: [three] } : null;
      model = () => reply(frame, { ...envelope, payload: {
        availability: cold ? 'unavailable' : 'available', backendId,
        catalogAvailability: cold ? 'available' : 'unavailable', catalog,
        models: rows.slice(offset, offset + pageSize), selected: cold ? null : recovered && operation !== 'setModel' ? four : selected,
        thinking: cold ? null : thinking, thinkingLevels: cold ? [] : ['off', 'high'],
        pagination: { snapshotId: name, provider: null, providerOffset: 0, modelOffset: offset,
          modelTotal: cold ? 1 : rows.length, runtimeModelTotal: rows.length, catalogModelTotal: cold ? 1 : 0,
          subagentModelTotal: 0, pageSize }
      } });
      return;
    }
    case 'control.status': {
      if (model) { model(); model = null; }
      if ((calls === 2 || calls === 10) && debug) { debug(); debug = null; }
      if (calls === 6 && permission) { permission(); permission = null; }
      return reply(frame, null);
    }
    default: throw new Error(`unexpected request: ${method}`);
  }
}
for (;;) {
  const frame = JSON.parse(read(read(4).readUInt32BE()));
  switch (frame.kind) {
    case 'desktop-hello':
      write(frame);
      write({ kind: 'desktop-selected', major: 1, minor: 0, families: ['agent', 'control'] });
      break;
    case 'desktop-accept': write({ kind: 'ready', agentEnabled: true }); break;
    case 'request': request(frame); break;
    case 'shutdown':
      assert.deepEqual([resumes, diagnostics, resolutions], [1, 2, 1]);
      assert.equal(calls, modelRequests.length);
      assert(!debug && !permission && !model);
      write({ kind: 'stopped' });
      process.exit(0);
    default: throw new Error(`unexpected frame: ${frame.kind}`);
  }
}
"#;

#[test]
#[ignore = "requires explicit PION_WIRE_TEST_NODE; uses a synthetic stdio peer, no SDK"]
fn workspace_model_picker_is_passive_and_setters_ignore_unrelated_work() {
    use super::super::CommandView;
    use crate::backend_commands::CommandSubmission;
    use serde_json::json;

    let (framing, _) = STATUS_PEER.split_once("const models =").unwrap();
    with_status_peer(&[framing, WARM_PEER].concat(), |workspace, view, panel, window, cx| {
        pump_until(workspace, cx, |w| !w.chat.catalog.rows(w.chat.cwd()).is_empty());
        let route = workspace.chat.catalog.rows(workspace.chat.cwd())[0].route.clone();
        workspace.chat.select(&route).unwrap();
        view.update(cx, |view, cx| view.set_chat_context(false, &route, CHAT_TAB, window, cx));
        let warm = workspace.chat.selection().unwrap().clone();
        let model = request(&warm, SessionControl::Model);
        let thinking = request(&warm, SessionControl::Thinking);
        pump_until(workspace, cx, |w| w.chat.can_resume());
        workspace.handle_session_control(&model, view, window, cx);
        assert!(!workspace.chat.advance_row_open());
        settle_models(workspace, 0, cx);
        assert_eq!(model_names(workspace), ["three"]);
        workspace.handle_session_control(&thinking, view, window, cx);
        assert!(workspace.models.thinking_scale().is_none());
        assert!(!workspace.advance_models(true, false) && !workspace.chat.advance_row_open());
        action(workspace, view, ModelAction::Close, window, cx);

        workspace.chat.open_session_row(&route).unwrap();
        assert!(workspace.chat.advance_row_open());
        pump_until(workspace, cx, |w| w.chat.current_yolo() == Some(false) && w.chat.trusted() && w.chat.policy_ready());
        assert!(workspace.chat.can_stop() && workspace.model_runtime_status(&warm).is_none());
        assert_eq!(workspace.status_control_admission(&route), (true, true, true, true));
        let ticket = workspace.chat.tickets().get();
        workspace.advance_models(true, false);
        assert!(!workspace.models.pending()); // A warm producer alone triggers no catalog read.
        assert_eq!(workspace.chat.tickets().get(), ticket);

        workspace.project_chat(view, &route, cx);
        let receipt = view.read(cx).backend_draft_receipt(&route, cx).unwrap();
        let editor = view.update(cx, |view, cx| view.restore_backend_draft(&route, &receipt, "/debug",
            &crate::draft_media::DraftMedia::default(), window, cx)).unwrap();
        assert!(matches!(workspace.submit_slash_business("/debug", warm.clone(), CommandView::capture(view, window), editor.clone(), cx),
            CommandSubmission::Pending(_)));
        assert_eq!(workspace.status_control_admission(&route), (true, true, true, true));
        assert!(workspace.command_draft.is_some());
        workspace.handle_session_control(&model, view, window, cx);
        workspace.project_chat(view, &route, cx);
        assert_eq!(panel.read(cx).model_search(&route).unwrap().kind, ModelSearchKind::Model);
        assert!(workspace.models.pending() && workspace.commands.pending());
        assert!(!workspace.chat.advance_row_open());

        // The folded picker still consumes its scoped read as status metadata.
        action(workspace, view, ModelAction::Close, window, cx);
        assert!(workspace.models.pending() && workspace.models.search().is_none());
        release_peer(workspace, 1);
        pump_until(workspace, cx, |w| !w.models.pending() && !w.commands.pending());
        assert_eq!(workspace.model_runtime_status(&warm).unwrap().model.as_deref(), Some("p/two · api"));
        assert!(workspace.models.search().is_none());
        assert_eq!(view.read(cx).backend_draft_receipt(&route, cx), Some(editor.clone()));

        workspace.chat.refresh_state().unwrap();
        pump_until(workspace, cx, |w| w.chat.can_stop() && w.chat.current_yolo() == Some(false));
        assert!(!workspace.chat.mutation_pending()); // Correlated running State, no waiting Send.
        assert!(!workspace.commands.pending() && !workspace.drafts.transaction_pending_for(&warm));
        assert_eq!(workspace.status_control_admission(&route), (true, true, true, true));
        assert!(matches!(workspace.submit_slash_business("/debug", warm.clone(), CommandView::capture(view, window), editor.clone(), cx),
            CommandSubmission::Pending(_)));
        workspace.handle_session_control(&thinking, view, window, cx);
        settle_models(workspace, 2, cx);
        assert!(workspace.models.thinking_scale().is_some());
        assert!(workspace.model_action_selection().is_some());
        action(workspace, view, ModelAction::Choose(1), window, cx);
        assert!(workspace.models.apply_pending());
        let mut yolo = request(&warm, SessionControl::Yolo);
        yolo.yolo = Some(false);
        let ticket = workspace.chat.tickets().get();
        workspace.handle_session_control(&request(&warm, SessionControl::Plan), view, window, cx);
        workspace.handle_session_control(&yolo, view, window, cx);
        assert_eq!(workspace.chat.tickets().get(), ticket, "actual model writer still owns the slot");
        pump_until(workspace, cx, |w| w.chat.status_thinking() == Some("high"));
        assert!(workspace.models.apply_pending());
        assert_eq!(workspace.status_control_admission(&route), (false, true, true, false));
        let check_status = |w: &Workspace| {
            assert_eq!(w.chat.status_mode(), Some(ConversationMode::Build));
            assert_eq!(w.chat.status_yolo(), Some(false));
            assert_eq!(w.chat.status_subagents(), Some(true));
            assert_eq!(w.run_summary(Default::default()).sample.unwrap()["used"], 800);
        };
        check_status(workspace);
        settle_models(workspace, 3, cx);
        check_status(workspace);
        assert_eq!(workspace.status_control_admission(&route), (true, true, true, true));
        assert_eq!(workspace.models.thinking_scale().unwrap().current, Some(1));
        workspace.handle_session_control(&model, view, window, cx);
        workspace.project_chat(view, &route, cx);
        let opening = panel.read(cx).model_search(&route).unwrap();
        assert_eq!(opening.kind, ModelSearchKind::Model);
        assert_eq!(model_names(workspace), ["one"]);
        assert!(workspace.advance_models(true, false) && workspace.models.pending());
        settle_models(workspace, 4, cx); // Continues the existing page, no second Snapshot.
        assert_eq!(model_names(workspace), ["one", "two"]);
        assert_eq!(workspace.models.search(), Some(opening));
        assert!(workspace.chat.can_stop() && !workspace.chat.mutation_pending());

        let target = warm.target.wire(warm.revision);
        assert!(workspace.drafts.stage_destination(&warm, editor.clone(), &json!({
            "domain":"sessions", "operation":"effect.ack", "target":target,
            "intentRevision":1, "args":{"target":target, "viewEpoch":workspace.chat.epoch(),
                "effectId":"fixture-fork", "draftRevision":editor.revision - 1, "appliedReceipt":editor.revision}
        }), false));
        workspace.media.prepare(MediaContext { selection: warm.clone(), draft: editor.clone() },
            Default::default(), vec![PathBuf::from(&warm.target.cwd).join("fixture.png")]).unwrap();
        assert!(workspace.media.is_busy() && workspace.commands.pending() && workspace.drafts.transaction_pending_for(&warm));
        assert_eq!(workspace.status_control_admission(&route), (true, true, true, true));
        // Exercise a real response pending in the synthetic owner. The panel's
        // click bookkeeping is separate and does not own the models lane.
        workspace.owner.borrow_mut().request(AgentMethod::PermissionResolve,
            json!({"requestId":"fixture-permission", "resolution":"deny"}), 2_000_000).unwrap();
        action(workspace, view, ModelAction::Choose(0), window, cx);
        assert!(workspace.models.apply_pending());
        settle_models(workspace, 5, cx);
        assert_eq!(workspace.model_runtime_status(&warm).unwrap().model.as_deref(), Some("p/one · api"));
        assert_eq!(workspace.models.completed_search(), Some(opening));
        assert!(workspace.models.controls().is_none());
        workspace.handle_session_control(&model, view, window, cx);
        action(workspace, view, ModelAction::Refresh, window, cx);
        assert!(workspace.models.pending()); // Stale read stays in flight across the selection.

        workspace.chat.select_draft(B).unwrap();
        view.update(cx, |view, cx| view.set_chat_context(false, B, CHAT_TAB, window, cx));
        pump_until(workspace, cx, |w| w.chat.draft_selection_ready() && w.chat.trusted() && w.chat.policy_ready());
        let b = workspace.chat.selection().unwrap().clone();
        assert!(workspace.drafts.transaction_pending_for(&warm));
        assert!(!workspace.drafts.transaction_pending_for(&b));
        assert_eq!(workspace.status_control_admission(B), (true, true, true, false));
        workspace.project_chat(view, B, cx);
        // The mock Models service answers for an existing recovery lease.
        workspace.model_recovery = Some(b.clone());
        workspace.action(&WorkspaceRequest { revision: b.revision, action: WorkspaceAction::OpenModels }, view, window, cx);
        workspace.project_chat(view, B, cx);
        let b_opening = panel.read(cx).model_search(B).unwrap();
        assert_eq!(b_opening.kind, ModelSearchKind::Model);
        assert!(!workspace.chat.advance_draft_start());
        assert!(!workspace.advance_models(true, false));
        assert!(workspace.models.pending() && workspace.commands.pending());
        assert!(model_names(workspace).is_empty());
        settle_models(workspace, 6, cx); // Old warm read drains without publishing rows to B.
        assert_eq!(workspace.models.search(), Some(b_opening));
        assert!(model_names(workspace).is_empty());
        assert!(workspace.model_action_selection().is_none());
        assert!(workspace.advance_models(true, false) && workspace.models.pending());
        settle_models(workspace, 7, cx);
        assert_eq!(model_names(workspace), ["three", "four"]);
        assert!(workspace.commands.pending() && workspace.drafts.transaction_pending_for(&warm));
        let ticket = workspace.chat.tickets().get();
        workspace.handle_session_control(&request(&b, SessionControl::Thinking), view, window, cx);
        assert!(workspace.models.thinking_scale().is_some());
        workspace.handle_session_control(&request(&b, SessionControl::Model), view, window, cx);
        assert_eq!(workspace.chat.tickets().get(), ticket);
        assert!(!workspace.chat.advance_draft_start());
        action(workspace, view, ModelAction::Choose(0), window, cx);
        assert!(workspace.models.apply_pending());
        settle_models(workspace, 8, cx);

        // A cold draft presents an empty Thinking page and read-only cards.
        workspace.chat.select_draft(A).unwrap();
        view.update(cx, |view, cx| view.set_chat_context(false, A, CHAT_TAB, window, cx));
        pump_until(workspace, cx, |w| w.chat.draft_selection_ready() && w.chat.trusted() && w.chat.policy_ready());
        let a = workspace.chat.selection().unwrap().clone();
        workspace.handle_session_control(&request(&a, SessionControl::Thinking), view, window, cx);
        assert!(!workspace.chat.advance_draft_start());
        release_peer(workspace, 9);
        pump_until(workspace, cx, |w| !w.models.pending() && !w.commands.pending());
        assert!(workspace.models.thinking_scale().is_none());
        workspace.handle_session_control(&request(&a, SessionControl::Model), view, window, cx);
        assert_eq!(model_names(workspace), ["three"]);
        assert!(workspace.models.controls().unwrap().0.contains("仅浏览模型目录"));
        let ticket = workspace.chat.tickets().get();
        action(workspace, view, ModelAction::Choose(0), window, cx);
        assert!(!workspace.chat.advance_draft_start() && !workspace.advance_models(true, false));
        assert_eq!(workspace.chat.tickets().get(), ticket);
    });
}
