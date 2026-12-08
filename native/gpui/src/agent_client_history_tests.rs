//! Transport-only tests; the optional stdio fixture loads no sidecar or SDK.
use super::*;
use std::{future::Future,pin::Pin,task::{Context,Poll,Wake,Waker},time::Instant};

fn page(before:Option<u64>)->Value {
    json!({"target":{"cwd":"/fixture","sessionPath":"/fixture/session.jsonl","sessionId":"test","selectionRevision":1},
        "before":before,"limit":1,"sourceRevision":before.map(|_|"test-revision")})
}
fn index(cursor:u64)->Value {
    json!({"target":page(None)["target"],"sourceRevision":"test-revision","cursor":cursor,
        "snapshotId":"history-11111111-1111-4111-8111-111111111111"})
}

#[test]
fn private_history_command_wakes_the_existing_guardian_and_shares_owner_budget() {
    let (lane,commands,hints)=CommandLane::channel(32);
    let port=HistoryReadPort {lane:Arc::downgrade(&lane),mode:AgentMode::ReadOnly};
    let require_send=|_:&dyn Send|{};
    require_send(&port);
    let mut invalid=Box::pin(port.read_page(Value::Null));
    let mut cx=Context::from_waker(Waker::noop());
    assert!(matches!(invalid.as_mut().poll(&mut cx),Poll::Ready(Err(_))));
    assert!(commands.try_recv().is_err());assert!(hints.try_recv().is_err());
    drop(invalid);

    // Simulate 27 other owner admissions, then use up the remaining ordinary
    // slot. The original control reserve is still usable on the same queue.
    let mut occupied=(0..27).map(|_|PendingSlot::reserve(&lane.pending,AgentMethod::Status).unwrap()).collect::<Vec<_>>();
    let mut future=Box::pin(port.read_page(page(Some(1))));
    require_send(&future);
    assert!(future.as_mut().poll(&mut cx).is_pending());
    assert!(hints.try_recv().is_ok());
    let Ok(CommandEntry::History {mut reply,..})=commands.try_recv() else {panic!("history command missing");};
    for _ in 0..4 {
        assert!(PendingSlot::reserve(&lane.pending,AgentMethod::HistoryPage).is_err());
        occupied.push(PendingSlot::reserve(&lane.pending,AgentMethod::ClipboardAck).unwrap());
    }
    assert!(PendingSlot::reserve(&lane.pending,AgentMethod::ClipboardAck).is_err());
    reply.slot.commit();drop(future);drop(port);
    assert_eq!(lane.pending.load(Ordering::Acquire),32);
    reply.settle(Ok(HistoryReadResponse {connection_epoch:1,id:2,result:Ok(Value::Null)}));
    assert_eq!(lane.pending.load(Ordering::Acquire),31);
    drop(occupied);
    assert_eq!(lane.pending.load(Ordering::Acquire),0);
}

#[test]
fn missing_private_reply_reports_transport_unknown_and_retains_wire_admission() {
    let (lane,commands,_)=CommandLane::channel(32);
    let port=HistoryReadPort {lane:Arc::downgrade(&lane),mode:AgentMode::Interactive};
    let mut cx=Context::from_waker(Waker::noop());
    let mut future=Box::pin(port.read_page(page(Some(1))));
    assert!(future.as_mut().poll(&mut cx).is_pending());
    let Ok(CommandEntry::History {mut reply,..})=commands.try_recv() else {panic!("history command missing");};
    reply.slot.commit();drop(reply);
    assert!(matches!(future.as_mut().poll(&mut cx),Poll::Ready(Err("history response unverified"))));
    assert_eq!(lane.pending.load(Ordering::Acquire),1);
    drop(lane);
    assert!(matches!(Box::pin(port.read_page(page(Some(1)))).as_mut().poll(&mut cx),
        Poll::Ready(Err("owner client unavailable"))));
}

#[test]
fn retired_history_is_rejected_before_enqueue_and_before_allocating_a_wire_id() {
    let (lane,commands,hints)=CommandLane::channel(32);
    let port=HistoryReadPort {lane:Arc::downgrade(&lane),mode:AgentMode::ReadOnly};
    let mut cx=Context::from_waker(Waker::noop());
    let already_retired=Arc::new(AtomicBool::new(true));
    let mut skipped=Box::pin(port.read_page_until_retired(page(Some(1)),already_retired));
    assert!(matches!(skipped.as_mut().poll(&mut cx),Poll::Ready(Err("history read retired"))));
    assert!(commands.try_recv().is_err() && hints.try_recv().is_err());
    assert_eq!(lane.pending.load(Ordering::Acquire),0);

    let mut wire=Session::new_read_only(7).unwrap();
    let hello=wire.hello().unwrap();
    wire.receive(&hello[4..]).unwrap();
    wire.receive(br#"{"kind":"desktop-selected","major":1,"minor":0,"families":["agent","control"]}"#).unwrap();
    wire.accept().unwrap();
    wire.receive(br#"{"kind":"ready","agentEnabled":false,"readOnly":true}"#).unwrap();
    let cancel=Arc::new(AtomicBool::new(false));
    let mut queued=Box::pin(port.read_index_until_retired(index(1),cancel.clone()));
    assert!(queued.as_mut().poll(&mut cx).is_pending());
    assert_eq!(lane.pending.load(Ordering::Acquire),1);
    cancel.store(true,Ordering::Release);
    let Ok(CommandEntry::History {params,retired,reply})=commands.try_recv() else {panic!("history command missing");};
    assert_eq!(reply.method,AgentMethod::HistoryIndex);
    assert!(reply.admit(&mut wire,params,retired.as_deref()).is_none());
    assert!(matches!(queued.as_mut().poll(&mut cx),Poll::Ready(Err("history read retired"))));
    assert_eq!((lane.pending.load(Ordering::Acquire),wire.pending_len()),(0,0));
    assert_eq!(wire.read(AgentMethod::HistoryPage,page(None),1).unwrap().0,1);
}

struct TestWake(SyncSender<()>);
impl Wake for TestWake {
    fn wake(self:Arc<Self>) {let _=self.0.try_send(());}
}
fn await_reply<F:Future>(mut future:Pin<&mut F>)->F::Output {
    // Only the test thread blocks. The read future and its wake path are the
    // same ones the GPUI executor polls in production.
    let (tx,rx)=mpsc::sync_channel(1);
    let waker=Waker::from(Arc::new(TestWake(tx)));
    let mut cx=Context::from_waker(&waker);
    let deadline=Instant::now()+Duration::from_secs(5);
    loop {
        if let Poll::Ready(value)=future.as_mut().poll(&mut cx) {return value;}
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now())).expect("private reply wake missing");
    }
}

#[test]
#[ignore = "requires explicit synthetic PION_READONLY_TEST_NODE and fresh PION_READONLY_TEST_ROOT"]
fn synthetic_stdio_pages_bypass_ui_and_close_drains_a_dropped_waiter() {
    let node=PathBuf::from(std::env::var_os("PION_READONLY_TEST_NODE").expect("explicit node"));
    let root=PathBuf::from(std::env::var_os("PION_READONLY_TEST_ROOT").expect("fresh root"));
    assert!(root.is_absolute());fs::create_dir(&root).unwrap();
    let entry=root.join("fixture.cjs");fs::write(&entry,FIXTURE).unwrap();
    let paths=ReadOnlyPaths {node,entry:entry.clone(),runtime_entry:entry,user_data:root.join("profile"),sdk_agent_dir:root.join("sdk"),
        catalog_coding_root:None,catalog_ai_root:None,preview_executable:None,external_opener:None,node_pty_root:None,notification_executable:None};
    let mut client=ReadOnlyClient::spawn_interactive(paths,7).unwrap();
    let next=||client.next_timeout(Duration::from_secs(5)).unwrap();
    assert!(matches!(next(),ClientEvent::Started {epoch:7,..}));
    assert!(matches!(next(),ClientEvent::Ready {epoch:7}));
    // Deliberately collide with the transport's private marker. G1 request id,
    // not the local placeholder, picks the reply destination.
    client.read(AgentMethod::HistoryPage,page(None),u64::MAX).unwrap();
    assert!(matches!(next(),ClientEvent::Response(r) if r.id==1 && r.ticket==u64::MAX));
    let port=client.history_read_port().unwrap();
    for n in 1..=12 {
        let reply=await_reply(Box::pin(port.read_page(page(Some(n)))).as_mut()).unwrap();
        assert_eq!((reply.connection_epoch,reply.id),(7,n+1));
        if n==1 {assert_eq!(reply.result.unwrap_err(),"operation-busy");}
        else {assert_eq!(reply.result.unwrap(),json!(n));}
    }
    assert!(client.try_event().unwrap().is_none());
    let cancel=Arc::new(AtomicBool::new(false));
    let mut deferred=Box::pin(port.read_index_until_retired(index(13),cancel.clone()));
    let mut cx=Context::from_waker(Waker::noop());
    assert!(deferred.as_mut().poll(&mut cx).is_pending());
    assert!(matches!(next(),ClientEvent::Domain(Incoming::Event {sequence:1,..})));
    cancel.store(true,Ordering::Release);
    assert!(deferred.as_mut().poll(&mut cx).is_pending());
    drop(deferred);
    assert_eq!(client.commands.pending.load(Ordering::Acquire),1);
    client.request_shutdown();
    assert!(client.history_read_port().is_none());
    assert_eq!(await_reply(Box::pin(port.read_page(page(Some(14)))).as_mut()).unwrap_err(),"connection retiring");
    drop(port);
    let ack=json!({"version":1,"id":"01234567-89ab-4def-8123-456789abcdef","ownerEpoch":7,
        "documentId":"11234567-89ab-4def-8123-456789abcdef","requestId":14,"contextDigest":"0".repeat(64),
        "textBytes":3,"textSha256":"0".repeat(64),"outcome":"not-dispatched"});
    client.request(AgentMethod::ClipboardAck,ack,42).unwrap();
    assert!(matches!(next(),ClientEvent::Response(r) if r.ticket==42 && r.id==15));
    let closed=client.wait_closed().unwrap();
    assert_eq!((closed.epoch(),closed.pending_at_shutdown()),(7,0));
    assert_eq!(client.commands.pending.load(Ordering::Acquire),0);
    fs::remove_dir_all(root).unwrap();
}

const FIXTURE:&str=r#"
const assert = require('node:assert/strict');
const negotiation = {major: 1, minor: 0, families: ['agent', 'control']};
let buffered = Buffer.alloc(0), lastId = 0, held;
function send(frame) {
  const body = Buffer.from(JSON.stringify(frame)), header = Buffer.alloc(4);
  header.writeUInt32BE(body.length);
  process.stdout.write(Buffer.concat([header, body]));
}
function resolve(id, value) { send({kind: 'response', id, ok: true, value}); }
function receive(frame) {
  if (frame.kind === 'desktop-hello') {
    send(frame);
    send({kind: 'desktop-selected', ...negotiation});
  } else if (frame.kind === 'desktop-accept') {
    send({kind: 'ready', agentEnabled: true});
  } else if (frame.kind === 'shutdown') {
    // The production peer would suppress the held reply after this boundary.
    assert.equal(held, undefined);
    assert.equal(lastId, 15);
    send({kind: 'stopped'});
    process.stdout.end();
    process.stdin.destroy();
  } else {
    assert.equal(frame.kind, 'request');
    assert.equal(frame.id, ++lastId);
    if (frame.method === 'clipboard.ack') {
      assert.equal(held, 14);
      resolve(held, null); held = undefined;
      resolve(frame.id, {acknowledged: true});
    } else {
      const index = frame.id === 14;
      assert.equal(frame.method, index ? 'session.history.index' : 'session.history.page');
      const n = index ? frame.params.cursor : frame.params.before;
      assert.equal(n ?? 0, frame.id - 1);
      if (index) {
        assert.equal(frame.params.snapshotId, 'history-11111111-1111-4111-8111-111111111111');
        held = frame.id;
        send({kind: 'event', sequence: 1, channel: 'pion:agent-state', value: null});
      } else if (n === 1) {
        send({kind: 'response', id: frame.id, ok: false, error: 'operation-busy'});
      } else resolve(frame.id, n);
    }
  }
}
process.stdin.on('data', chunk => {
  buffered = Buffer.concat([buffered, chunk]);
  while (buffered.length >= 4) {
    const end = 4 + buffered.readUInt32BE(0);
    if (buffered.length < end) break;
    const frame = JSON.parse(buffered.subarray(4, end));
    buffered = buffered.subarray(end);
    receive(frame);
  }
});
"#;
