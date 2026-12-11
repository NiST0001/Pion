//! Real G1 stdio, the production history driver and the GPUI background executor.
//! No window, SDK, session files or business service. Run with explicit Node and
//! a new absolute PION_HISTORY_TRANSPORT_TEST_ROOT beneath a private temp dir.
use super::*;
use pion_native_dev::{agent_client::ReadOnlyPaths, chat_state::EntryId};
use std::{
    fs,
    future::poll_fn,
    path::{Path, PathBuf},
    sync::Mutex,
    task::Waker,
    thread,
    time::{Duration, Instant},
};

const EPOCH: u64 = 17;
const WAIT: Duration = Duration::from_secs(5);
const TAIL: &str = "sdk-tail";

fn until<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(value) = check() { return value; }
        assert!(Instant::now() < deadline, "timed out: {what}");
        thread::sleep(Duration::from_millis(2));
    }
}

// Observe a positive Pending poll after cancellation with the actual reply
// withheld. The deadline bounds failure; elapsed time never proves Pending.
#[derive(Default)]
struct Probe {
    waker: Option<Waker>,
    next: Option<mpsc::Sender<bool>>,
}
struct Flight {
    probe: Arc<Mutex<Probe>>,
    completed_at: Arc<Mutex<Option<Instant>>>,
    finished: mpsc::Receiver<()>,
}
impl Flight {
    fn assert_pending(&self) {
        let (send, receive) = mpsc::channel();
        let waker = {
            let mut probe = self.probe.lock().unwrap();
            assert!(probe.next.replace(send).is_none());
            probe.waker.clone().expect("held request's polling waker")
        };
        waker.wake();
        assert!(receive.recv_timeout(WAIT).expect("worker must still await original G1 receipt"));
        assert_eq!(self.finished.try_recv(), Err(mpsc::TryRecvError::Empty));
    }
    fn finish(self) {
        self.finished.recv_timeout(WAIT).expect("history worker did not finish");
    }
}

fn fixture(case: &str, run: impl FnOnce(&mut BackendChat, &mpsc::Receiver<Flight>, &Path)) {
    let node = PathBuf::from(std::env::var_os("PION_WIRE_TEST_NODE").expect("explicit Node"));
    let parent = PathBuf::from(std::env::var_os("PION_HISTORY_TRANSPORT_TEST_ROOT").expect("fresh fixture base"));
    assert!(node.is_absolute() && parent.is_absolute());
    // Separate cases support running the fixtures in one test binary invocation.
    // Refuse pre-existing per-case paths, never replace an existing fixture.
    match fs::create_dir(&parent) {
        Ok(()) => (),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && parent.is_dir() => (),
        Err(error) => panic!("fixture base: {error}"),
    }
    let root = parent.join(case);
    fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    fs::write(root.join("case"), case).unwrap();
    let entry = root.join("peer.cjs");
    fs::write(&entry, if case.starts_with("pipeline") { include_str!("history_pipeline_peer.cjs") } else { PEER }).unwrap();
    let paths = ReadOnlyPaths {
        node, entry: entry.clone(), runtime_entry: entry, user_data: root.join("home"),
        sdk_agent_dir: root.join("sdk"), catalog_coding_root: None, catalog_ai_root: None,
        preview_executable: None, external_opener: None, node_pty_root: None, notification_executable: None,
    };
    // Read-only spawn uses the fixture HOME and clears inherited Node env.
    let owner = Rc::new(RefCell::new(ReadOnlyOwner::new(EPOCH)));
    owner.borrow_mut().connect(paths).unwrap();
    until("owner Ready", || {
        let mut owner = owner.borrow_mut();
        let events = owner.poll();
        assert_ne!(owner.state(), OwnerState::Failed, "{events:?}");
        events.into_iter().find(|event| matches!(event, OwnerEvent::Ready { epoch: EPOCH }))
    });
    let mut chat = BackendChat::new(owner.clone(), root.to_str().unwrap().into()).unwrap();
    chat.tickets.set(100); // G1 IDs begin at 1; local tickets deliberately do not.
    let executor = gpui_platform::background_executor();
    let projection = executor.clone();
    chat.set_history_executor(move |job| projection.spawn(async move { job(); }).detach());
    let (started, flights) = mpsc::channel();
    chat.set_history_async_executor(move |mut task| {
        let (done, finished) = mpsc::channel();
        let probe = Arc::new(Mutex::new(Probe::default()));
        let completed_at = Arc::new(Mutex::new(None));
        assert!(started.send(Flight { probe: probe.clone(), completed_at: completed_at.clone(), finished }).is_ok());
        executor.spawn(async move {
            poll_fn(|cx| {
                let check = {
                    let mut probe = probe.lock().unwrap();
                    probe.waker = Some(cx.waker().clone());
                    probe.next.take()
                };
                let result = task.as_mut().poll(cx);
                if let Some(check) = check { let _ = check.send(result.is_pending()); }
                result
            }).await;
            *completed_at.lock().unwrap() = Some(Instant::now());
            probe.lock().unwrap().waker = None;
            let _ = done.send(());
        }).detach();
    });
    select(&mut chat, "a");
    run(&mut chat, &flights, &root);
    assert!(chat.history_read_roots().is_empty());
    assert!(chat.advance_history_load().is_none());
    // Any leaked private response would be an unexpected owner event (or
    // trigger the owner's response-identity fault).
    assert!(owner.borrow_mut().poll().is_empty());
    owner.borrow_mut().request_shutdown();
    until("clean owner Closed after Node exit and EOF", || {
        let mut owner = owner.borrow_mut();
        let events = owner.poll();
        assert_ne!(owner.state(), OwnerState::Failed, "{events:?}");
        events.into_iter().find(|event| matches!(event, OwnerEvent::Closed { epoch: EPOCH }))
    });
    assert!(owner.borrow().close_observed() && !owner.borrow().is_pending());
    fs::remove_dir_all(&root).unwrap();
}

fn select(chat: &mut BackendChat, id: &str) {
    // Install a local selection without host catalog/selection business calls.
    // Retirement, activation and subsequent history requests are production paths.
    let revision = chat.advance().unwrap();
    chat.retire_display();
    let scope = Selection {
        route: id.into(), revision,
        target: ConversationTarget {
            cwd: chat.cwd().into(),
            session_path: Some(Path::new(chat.cwd()).join(format!("{id}.jsonl")).to_str().unwrap().into()),
            session_id: Some(id.into()),
        },
    };
    chat.selected = Some(scope.clone());
    chat.activate_history(&scope).unwrap();
}

fn start(chat: &mut BackendChat, flights: &mpsc::Receiver<Flight>, id: u64, ticket: u64) -> Flight {
    assert_eq!(chat.read_history(HistoryAction::Latest, None), Ok(ticket));
    let reply = until("root wire reply", || {
        let events = chat.owner.borrow_mut().poll();
        if events.is_empty() { return None; }
        assert_eq!(events.len(), 1, "{events:?}");
        let OwnerEvent::Response(reply) = events.into_iter().next().unwrap() else { panic!("expected root response"); };
        Some(reply)
    });
    assert_eq!((reply.connection_epoch, reply.id, reply.ticket, reply.method), (EPOCH, id, ticket, Method::HistoryPage));
    assert!(matches!(chat.handle_event(OwnerEvent::Response(reply)), Some(BackendEvent::Changed)));
    flights.recv_timeout(WAIT).expect("history executor did not start")
}

fn preview(chat: &mut BackendChat, root: &Path) -> u64 {
    assert!(matches!(until("Context publication", || chat.advance_history_load()), BackendEvent::Changed));
    assert_eq!(chat.history_read_roots(), [(101, false)]);
    let view = chat.history().unwrap();
    assert_eq!(view.entries().iter().map(|row| &row.id).collect::<Vec<_>>(), [&EntryId::Sdk(TAIL.into())]);
    assert!(view.is_context_preview() && view.pending() && !view.loaded() && !view.has_complete_cache());
    assert_eq!((view.source_revision(), view.source_total()), (Some("a-frozen"), Some(5)));
    assert!(view.completed_read_ticket().is_none() && view.index().is_none());
    assert_eq!(view.physical_position(TAIL), None);
    // A real index request has reached the peer, which withholds that exact ID.
    until("peer holds first index G1 id 2", || fs::read_to_string(root.join("held-index")).ok().filter(|id| id == "2"));
    view.render_key(&EntryId::Sdk(TAIL.into())).unwrap()
}

const EXPECTED: [(&str, u64); 5] = [("sdk-first", 0), ("sdk-second", 1), ("sdk-third", 2), ("sdk-fourth", 3), (TAIL, 4)];

fn assert_index(view: &HistoryLive) {
    let index = view.index().unwrap();
    assert_eq!((view.index_ticket(), view.retained_index_ticket()), (Some(101), Some(101)));
    assert_eq!((index.source_revision.as_str(), index.total, index.leaf_id.as_deref()), ("a-frozen", 5, Some(TAIL)));
    assert!(index.landmarks.iter().map(|row| (row.entry_id.as_str(), row.entry_index)).eq(EXPECTED));
}

fn early_index(chat: &mut BackendChat, root: &Path, key: u64) {
    let revision = chat.history().unwrap().display_revision();
    until("peer holds first full chunk G1 id 4", || fs::read_to_string(root.join("held-body")).ok().filter(|id| id == "4"));
    assert!(matches!(until("early index publication", || chat.advance_history_load()), BackendEvent::Changed));
    assert_eq!(chat.history_read_roots(), [(101, false)]);
    let view = chat.history().unwrap();
    assert!(view.has_early_index() && view.is_context_preview() && view.pending() && !view.loaded() && !view.has_complete_cache());
    assert_eq!(view.entries().iter().map(|row| &row.id).collect::<Vec<_>>(), [&EntryId::Sdk(TAIL.into())]);
    assert_eq!((view.render_key(&EntryId::Sdk(TAIL.into())), view.display_revision()), (Some(key), revision));
    assert!(view.completed_read_ticket().is_none() && view.image_page_ticket().is_none());
    assert_eq!(view.physical_position(TAIL), None);
    assert_index(view);
    // The rail already covers user IDs that are not yet present in Context.
    assert!(!view.context_user_anchor("sdk-first"));
}

fn finished(chat: &mut BackendChat, root: u64, accepted: bool, current: bool) {
    assert!(matches!(chat.advance_history_load(), Some(BackendEvent::HistoryFinished {
        ticket, accepted: ok, current: same,
    }) if (ticket, ok, same) == (root, accepted, current)));
}

#[test]
#[ignore = "requires PION_WIRE_TEST_NODE and fresh PION_HISTORY_TRANSPORT_TEST_ROOT"]
fn context_then_complete_rail_then_full_drains_without_ui_owner_polling() {
    fixture("full", |chat, flights, root| {
        let flight = start(chat, flights, 1, 101);
        let key = preview(chat, root);
        fs::write(root.join("release-index"), []).unwrap();
        until("peer holds second index G1 id 3", || fs::read_to_string(root.join("held-index-next")).ok().filter(|id| id == "3"));
        assert!(chat.advance_history_load().is_none());
        assert!(chat.history().unwrap().index().is_none(), "partial index must stay private");
        fs::write(root.join("release-index-next"), []).unwrap();
        early_index(chat, root, key);
        flight.assert_pending();
        let early = chat.history().unwrap().index().unwrap().landmarks.clone();
        fs::write(root.join("release-body"), []).unwrap();
        // The three private body continuations drain without a UI polling baton.
        flight.finish();
        assert!(chat.history().unwrap().is_context_preview());
        finished(chat, 101, true, true);
        let full = chat.history().unwrap();
        assert!(full.loaded() && full.has_complete_cache() && !full.pending() && !full.is_context_preview());
        assert_eq!((full.completed_read_ticket(), full.index_ticket(), full.transport_ticket()), (Some(101), Some(101), 104));
        assert_eq!((full.source_revision(), full.source_total()), (Some("a-frozen"), Some(5)));
        assert_eq!(full.render_key(&EntryId::Sdk(TAIL.into())), Some(key));
        assert!(full.entries().iter().map(|row| row.id.clone())
            .eq(EXPECTED.map(|(id, _)| EntryId::Sdk(id.into()))));
        assert!(!full.has_early_index());
        assert_eq!(full.physical_position(TAIL), Some(4));
        assert_index(full);
        assert!(!Arc::ptr_eq(&early, &full.index().unwrap().landmarks), "final branch index replaces the early projection");
    });
}

#[test]
#[ignore = "requires PION_WIRE_TEST_NODE and fresh PION_HISTORY_TRANSPORT_TEST_ROOT"]
fn cancelled_history_drains_held_reply_without_dispatch_or_cross_scope_adoption() {
    fixture("cancel", |chat, flights, root| {
        let a = start(chat, flights, 1, 101);
        preview(chat, root);
        select(chat, "b");
        // B's root G1 ID 3 completes before A's held index G1 ID 2.
        start(chat, flights, 3, 102).finish();
        finished(chat, 102, true, true);
        assert_eq!(chat.history_read_roots(), [(101, false)]);
        a.assert_pending();
        assert!(chat.advance_history_load().is_none());
        fs::write(root.join("release-index"), []).unwrap();
        a.finish(); // A's original nonterminal index receipt must not start a new page.
        finished(chat, 101, false, false);
        let b = chat.history().unwrap();
        assert_eq!(b.target().session_id, "b");
        assert_eq!((b.completed_read_ticket(), b.index_ticket(), b.source_revision()), (Some(102), Some(102), Some("b-frozen")));
        assert_eq!(b.entries().iter().map(|row| &row.id).collect::<Vec<_>>(), [&EntryId::Sdk("sdk-b".into())]);
    });
}

#[test]
#[ignore = "requires PION_WIRE_TEST_NODE and fresh PION_HISTORY_TRANSPORT_TEST_ROOT"]
fn failed_full_history_preserves_context_until_explicit_retry() {
    fixture("retry", |chat, flights, root| {
        let flight = start(chat, flights, 1, 101);
        let key = preview(chat, root);
        fs::write(root.join("release-index"), []).unwrap();
        early_index(chat, root, key);
        fs::write(root.join("release-body"), []).unwrap();
        flight.finish();
        finished(chat, 101, false, true);
        let view = chat.history().unwrap();
        assert_eq!(view.error(), Some("history read failed"));
        assert!(view.is_context_preview() && !view.pending() && view.completed_read_ticket().is_none());
        assert!(view.has_early_index());
        assert_index(view);
        assert_eq!((view.source_revision(), view.source_total(), view.render_key(&EntryId::Sdk(TAIL.into()))),
            (Some("a-frozen"), Some(5), Some(key)));
        chat.start_initial_history();
        assert!(chat.advance_history_load().is_none() && chat.history_read_roots().is_empty());
        assert_eq!(chat.tickets.get(), 103);
        fs::write(root.join("retry"), []).unwrap();
        start(chat, flights, 6, 104).finish();
        finished(chat, 104, true, true);
        let full = chat.history().unwrap();
        assert!(full.loaded() && !full.is_context_preview() && full.error().is_none());
        assert_eq!((full.completed_read_ticket(), full.index_ticket(), full.source_revision()), (Some(104), Some(104), Some("a-retry")));
        assert_eq!(full.render_key(&EntryId::Sdk(TAIL.into())), Some(key));
    });
}

#[test]
#[ignore = "requires PION_WIRE_TEST_NODE and fresh PION_HISTORY_TRANSPORT_TEST_ROOT"]
fn malformed_terminal_index_page_leaves_context_and_full_body_read_intact() {
    fixture("index-error", |chat, flights, root| {
        let flight = start(chat, flights, 1, 101);
        let key = preview(chat, root);
        fs::write(root.join("release-index"), []).unwrap();
        until("body continues after index failure", || fs::read_to_string(root.join("held-body")).ok().filter(|id| id == "4"));
        assert!(chat.advance_history_load().is_none());
        let view = chat.history().unwrap();
        assert!(view.index().is_none() && view.error().is_none() && view.is_context_preview() && !view.loaded());
        fs::write(root.join("release-body"), []).unwrap();
        flight.finish();
        finished(chat, 101, true, true);
        let full = chat.history().unwrap();
        assert!(full.loaded() && full.error().is_none());
        assert_eq!(full.render_key(&EntryId::Sdk(TAIL.into())), Some(key));
        assert_index(full);
    });
}

#[path = "history_pipeline_tests.rs"]
mod pipeline;

const PEER: &str = r#"
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const root = __dirname;
const local = name => path.join(root, name);
const scenario = fs.readFileSync(local('case'), 'utf8');
const idsA = ['sdk-first', 'sdk-second', 'sdk-third', 'sdk-fourth', 'sdk-tail'];
const snapshot = 'history-11111111-1111-4111-8111-111111111111';
const newSnapshot = 'history-22222222-2222-4222-8222-222222222222';
let buffer = Buffer.alloc(0), count = 0, held, stopped = false;
const pending = new Map();
function send(frame) {
  const body = Buffer.from(JSON.stringify(frame)), header = Buffer.alloc(4);
  header.writeUInt32BE(body.length);
  fs.writeSync(1, Buffer.concat([header, body]));
}
function reply(request, value) {
  assert.equal(pending.get(request.params.target.sessionId), request.id);
  send({kind: 'response', id: request.id, ...(value === null
    ? {ok: false, error: 'operation-failed'} : {ok: true, value})});
  pending.delete(request.params.target.sessionId);
}
function page(request, sourceRevision, offset, next, {context = false, fresh = false, ids = idsA} = {}) {
  const rows = (context ? ids.slice(-1) : ids.slice(offset, next)).map(id =>
    ({type: 'message', id, message: {role: 'user', content: 'same fixture text'}}));
  return {target: request.params.target, sourceRevision, ...(context ? {context: true} : {}),
    transfer: {snapshotId: fresh ? newSnapshot : snapshot, baseRevision: null, prefix: 0,
      offset, next, total: ids.length, done: next === ids.length},
    page: {entries: rows, toolResults: [], start: offset, end: context ? rows.length : next,
      total: context ? rows.length : ids.length, leafId: ids.at(-1), mode: 'build'}};
}
function index(request, malformed = false) {
  const start = request.params.cursor;
  const end = start === 0 ? 2 : idsA.length;
  return {target: request.params.target, sourceRevision: malformed ? 'foreign-source' : 'a-frozen',
    index: {sessionPath: request.params.target.sessionPath, totalEntries: idsA.length, leafId: idsA.at(-1),
      landmarks: idsA.slice(start, end).map((entryId, i) => ({entryId, entryIndex: start + i, ordinal: start + i + 1,
        snippet: 'same fixture text'}))}, indexPage: {start, end, total: idsA.length}};
}
function hold(request, marker, gate, value) {
  assert.equal(held, undefined);
  held = {request, gate, value};
  fs.writeFileSync(local(marker), String(request.id), {flag: 'wx'});
}
function receive(request) {
  switch (request.kind) {
    case 'desktop-hello':
      send(request); send({kind: 'desktop-selected', major: 1, minor: 0, families: ['agent', 'control']}); return;
    case 'desktop-accept':
      assert(process.argv.includes('--read-only'));
      send({kind: 'ready', agentEnabled: false, readOnly: true}); return;
    case 'shutdown':
      assert.equal(pending.size, 0);
      assert.equal(count, scenario === 'cancel' ? 3 : 6);
      assert(fs.existsSync(local('release-index')));
      stopped = true;
      send({kind: 'stopped'});
      return;
  }
  assert.equal(request.kind, 'request');
  assert.equal(request.id, ++count); // Real G1 ID, never a projection ticket.
  const b = scenario === 'cancel' && count === 3;
  const indexPage = count === 2 || count === 3 && !b;
  assert.equal(request.method, indexPage ? 'session.history.index' : 'session.history.page');
  const fullError = scenario === 'retry' && count === 5;
  const retry = scenario === 'retry' && count === 6;
  const id = b ? 'b' : 'a';
  assert(!pending.has(id), 'overlapping history RPC for this root');
  pending.set(id, request.id);
  const p = request.params;
  assert.deepEqual(p.target, {cwd: root, sessionPath: local(id + '.jsonl'), sessionId: id, selectionRevision: b ? 2 : 1});
  if (indexPage) {
    assert.deepEqual(p, {target: p.target, sourceRevision: 'a-frozen', snapshotId: snapshot,
      cursor: count === 2 ? 0 : 2, limit: 4096});
    if (count === 2) hold(request, 'held-index', 'release-index', index(request));
    else if (scenario === 'full') hold(request, 'held-index-next', 'release-index-next', index(request));
    else reply(request, index(request, scenario === 'index-error'));
    return;
  }
  assert.equal(p.before, null);
  assert.equal(p.limit, null);
  assert.equal(p.context, count === 1 || b ? true : undefined);
  const continuation = !b && count >= 4 && !retry;
  assert.equal(p.sourceRevision, continuation ? 'a-frozen' : null);
  assert.deepEqual(p.transfer, {snapshotId: continuation ? snapshot : null,
    offset: continuation ? 2 * (count - 4) : 0, baseRevision: null});
  if (count === 1) reply(request, page(request, 'a-frozen', 0, 0, {context: true}));
  else if (b) {
    assert.equal(held.request.id, 2);
    reply(request, page(request, 'b-frozen', 0, 1, {fresh: true, ids: ['sdk-b']}));
  } else if (count === 4 && scenario !== 'cancel') {
    hold(request, 'held-body', 'release-body', page(request, 'a-frozen', 0, 2));
  } else if (fullError) {
    reply(request, null);
  } else if (retry) {
    assert.equal(held, undefined);
    assert(fs.existsSync(local('retry')), 'history retried before explicit action');
    reply(request, page(request, 'a-retry', 0, 5, {fresh: true}));
  } else if (['full', 'index-error'].includes(scenario) && (count === 5 || count === 6)) {
    reply(request, page(request, 'a-frozen', p.transfer.offset, count === 5 ? 4 : 5));
  } else assert.fail('unexpected history replay or continuation');
}
const gates = setInterval(() => {
  if (!held || !fs.existsSync(local(held.gate))) return;
  const {request, value} = held;
  held = undefined;
  reply(request, value);
}, 2);
process.stdin.on('data', data => {
  buffer = Buffer.concat([buffer, data]);
  while (buffer.length >= 4) {
    const end = 4 + buffer.readUInt32BE(0);
    if (buffer.length < end) break;
    const frame = JSON.parse(buffer.subarray(4, end));
    buffer = buffer.subarray(end);
    assert(!stopped);
    receive(frame);
  }
  if (stopped) {
    assert.equal(buffer.length, 0);
    clearInterval(gates);
    process.stdout.end();
    process.stdin.destroy();
  }
});
process.stdin.on('end', () => {
  clearInterval(gates);
  assert(stopped, 'EOF before shutdown');
});
"#;
