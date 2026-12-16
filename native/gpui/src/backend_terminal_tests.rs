use super::*;
use pion_native_dev::agent_wire::Response;

#[derive(Default)]
struct Recording(Vec<Value>);
impl Recording {
    fn drive(&mut self, model: &mut TerminalModel, exposed: bool, view: Option<(&str, Size)>) {
        model.drive(exposed, view, Instant::now() + Duration::from_secs(1), &mut |mut request| {
            let ticket = self.0.len() as u64 + 1;
            request["intentRevision"] = ticket.into();
            self.0.push(request);
            Some(ticket)
        });
    }
    fn reply(&self, model: &mut TerminalModel, index: usize, epoch: u64, payload: Value) -> bool {
        let mut value = self.0[index].clone();
        value.as_object_mut().unwrap().remove("args");
        value["payload"] = payload;
        model.event(&OwnerEvent::Response(Response { connection_epoch: epoch, ticket: index as u64 + 1, id: index as u64 + 1,
            method: AgentMethod::BusinessRequest, result: Ok(value) }))
    }
    fn last(&self, operation: &str, args: Value) -> usize {
        let index = self.0.len() - 1;
        assert_eq!(self.0[index]["domain"], "terminal");
        assert_eq!(self.0[index]["operation"], operation);
        assert_eq!(self.0[index]["target"], Value::Null);
        assert_eq!(self.0[index]["args"], args);
        index
    }
}

const CWD: &str = "/fixture/worktree";
const OTHER: &str = "/fixture/other";
fn opened() -> (TerminalModel, Recording, Size) {
    let mut terminal = TerminalModel::new(42, true);
    let mut wire = Recording::default();
    let size = Size::bounded(80, 24);
    wire.drive(&mut terminal, true, Some((CWD, size)));
    assert_eq!(wire.last("snapshot", json!({})), 0);
    assert!(wire.reply(&mut terminal, 0, 42, json!({"kind":"snapshot", "available":true,"terminals":[]})));
    wire.drive(&mut terminal, true, Some((CWD, size)));
    assert_eq!(wire.last("open", json!({"cwd":CWD,"cols":80,"rows":24})), 1);
    assert!(wire.reply(&mut terminal, 1, 42, json!({"kind":"opened","terminal":{
        "terminalId":"owned-a","cwd":CWD,"shell":"fixture","sequence":0,"exitCode":null
    }})));
    (terminal, wire, size)
}

#[test]
fn auto_open_waits_for_a_visible_measured_worktree_and_consumes_failures_once() {
    let mut terminal = TerminalModel::new(42, false);
    let mut wire = Recording::default();
    let size = Size::bounded(80, 24);
    terminal.enter();
    wire.drive(&mut terminal, true, Some((CWD, size)));
    assert!(wire.0.is_empty());

    let mut terminal = TerminalModel::new(42, true);
    wire.drive(&mut terminal, false, None);
    assert!(wire.0.is_empty());
    wire.drive(&mut terminal, true, Some((CWD, size)));
    assert!(wire.reply(&mut terminal, 0, 42, json!({"kind":"snapshot","available":true,"terminals":[]})));
    wire.drive(&mut terminal, true, None);
    terminal.retire_input();
    wire.drive(&mut terminal, false, None);
    assert_eq!(wire.0.len(), 1);
    wire.drive(&mut terminal, true, Some((OTHER, size)));
    assert_eq!(wire.last("open", json!({"cwd":OTHER,"cols":80,"rows":24})), 1);
    wire.drive(&mut terminal, true, Some((OTHER, size)));
    assert_eq!(wire.0.len(), 2);
    wire.reply(&mut terminal, 1, 42, json!({"kind":"failed"}));
    wire.drive(&mut terminal, true, None);
    wire.drive(&mut terminal, true, Some((OTHER, size)));
    assert_eq!(wire.0.len(), 2);
    assert_eq!(terminal.open_error.as_deref(), Some(OTHER));
    terminal.enter();
    wire.drive(&mut terminal, true, Some((OTHER, size)));
    assert_eq!(wire.last("open", json!({"cwd":OTHER,"cols":80,"rows":24})), 2);
}

#[test]
fn tab_visits_reuse_live_shells_and_open_a_new_worktree_once() {
    let (mut terminal, mut wire, size) = opened();
    wire.drive(&mut terminal, false, None);
    wire.drive(&mut terminal, true, Some((CWD, size)));
    terminal.enter(); // Re-selecting a tab that is already visible in a split.
    wire.drive(&mut terminal, true, Some((CWD, size)));
    assert_eq!(wire.0.iter().filter(|r| r["operation"] == "open").count(), 1);
    wire.drive(&mut terminal, true, Some((OTHER, size)));
    wire.last("open", json!({"cwd":OTHER,"cols":80,"rows":24}));
    assert!(terminal.accepts_input(CWD));
}

#[test]
fn recording_hidden_pull_incremental_input_resize_and_real_close_receipt() {
    let (mut terminal, mut wire, _) = opened();
    terminal.retire_input();
    wire.drive(&mut terminal, false, None);
    let read = wire.last("read", json!({"terminalId":"owned-a","after":0}));
    assert!(wire.reply(&mut terminal, read, 42, json!({"kind":"output","terminalId":"owned-a",
        "sequence":3,"reset":true,"lostOutput":true,"exitCode":null,"cursor":"page-1","data":"\u{1b}[31m"})));
    wire.drive(&mut terminal, true, None);
    let read = wire.last("read", json!({"terminalId":"owned-a","after":0,"cursor":"page-1"}));
    assert!(wire.reply(&mut terminal, read, 42, json!({"kind":"output","terminalId":"owned-a",
        "sequence":3,"reset":false,"exitCode":null,"cursor":null,"data":"A\u{1b}[6n"})));
    assert_eq!(terminal.current(CWD).unwrap().vt.grid().rows[0][0].c, 'A');
    assert!(terminal.current(CWD).unwrap().vt.lost);
    assert!(terminal.current(OTHER).is_none());
    assert!(!terminal.input(OTHER, "B"));
    assert!(terminal.input(CWD, "λ"));
    let resized = Size::bounded(97, 31);
    wire.drive(&mut terminal, true, Some((CWD, resized)));
    let resize = wire.last("resize", json!({"terminalId":"owned-a","cols":97,"rows":31}));
    let write = resize - 1;
    assert_eq!(wire.0[write]["operation"], "write");
    assert_eq!(wire.0[write]["args"], json!({"terminalId":"owned-a","data":"λ"}));
    assert!(!wire.reply(&mut terminal, write, 42, json!({"kind":"written","terminalId":"owned-a"})));
    terminal.request_close(CWD);
    wire.drive(&mut terminal, false, None);
    assert_eq!(wire.0.len(), resize + 1);
    assert!(wire.reply(&mut terminal, resize, 42, json!({"kind":"resized","terminalId":"owned-a"})));
    assert_eq!(terminal.current(CWD).unwrap().vt.size, resized);
    wire.drive(&mut terminal, false, None);
    let close = wire.last("close", json!({"terminalId":"owned-a"}));
    assert!(!terminal.current(CWD).unwrap().vt.closed);
    assert!(!terminal.input(CWD, "x"));
    assert!(!wire.reply(&mut terminal, close, 41, json!({"kind":"closed","terminalId":"owned-a"})));
    assert!(!terminal.current(CWD).unwrap().vt.closed);
    assert!(wire.reply(&mut terminal, close, 42, json!({"kind":"closed","terminalId":"owned-a"})));
    assert!(terminal.current(CWD).unwrap().vt.closed);
}

#[test]
fn natural_exit_keeps_the_last_screen_until_the_next_visit_then_reopens() {
    let (mut terminal, mut wire, size) = opened();
    wire.drive(&mut terminal, false, None);
    let first = wire.last("read", json!({"terminalId":"owned-a","after":0}));
    assert!(wire.reply(&mut terminal, first, 42, json!({"kind":"output","terminalId":"owned-a",
        "sequence":2,"reset":true,"exitCode":null,"cursor":null,"data":"A"})));
    wire.drive(&mut terminal, true, Some((CWD, size)));
    if wire.0.len() == first + 1 {
        terminal.current_mut(CWD).unwrap().next_read = Instant::now();
        wire.drive(&mut terminal, true, Some((CWD, size)));
    }
    let read = wire.last("read", json!({"terminalId":"owned-a","after":2}));
    assert!(wire.reply(&mut terminal, read, 42, json!({"kind":"output","terminalId":"owned-a",
        "sequence":3,"reset":false,"exitCode":7,"cursor":null,"data":"B"})));
    let session = terminal.current(CWD).unwrap();
    assert_eq!(session.vt.meta.exit_code, Some(7));
    assert_eq!(session.vt.grid().rows[0][1].c, 'B');
    assert!(!terminal.input(CWD, "C"));
    wire.drive(&mut terminal, true, Some((CWD, size)));
    assert_eq!(wire.0.len(), read + 1);

    wire.drive(&mut terminal, false, None);
    wire.drive(&mut terminal, true, Some((CWD, size)));
    let close = wire.last("close", json!({"terminalId":"owned-a"}));
    wire.drive(&mut terminal, true, Some((CWD, size)));
    assert_eq!(wire.0.len(), close + 1);
    assert!(wire.reply(&mut terminal, close, 42, json!({"kind":"closed","terminalId":"owned-a"})));
    wire.drive(&mut terminal, true, Some((CWD, size)));
    let reopen = wire.last("open", json!({"cwd":CWD,"cols":80,"rows":24}));
    assert_eq!(terminal.current(CWD).unwrap().vt.grid().rows[0][1].c, 'B');
    assert!(wire.reply(&mut terminal, reopen, 42, json!({"kind":"opened","terminal":{
        "terminalId":"owned-b","cwd":CWD,"shell":"fixture","sequence":0,"exitCode":null
    }})));
    assert_eq!(terminal.sessions.len(), 1);
    assert_eq!(terminal.current(CWD).unwrap().vt.meta.terminal_id, "owned-b");
}

#[test]
fn typing_follows_the_cursor_and_pulls_echo_after_the_write() {
    let (mut terminal, mut wire, size) = opened();
    let s = terminal.current_mut(CWD).unwrap();
    assert!(s.vt.output(serde_json::from_value(json!({"terminalId":"owned-a", "sequence":1,
        "reset":true, "data":"line\r\n".repeat(40)})).unwrap()));
    s.vt.scroll(10);
    assert!(s.vt.term.grid().display_offset() > 0);
    s.next_read = Instant::now() + Duration::from_secs(3600);
    assert!(terminal.input(CWD, "x"));
    assert_eq!(terminal.current(CWD).unwrap().vt.term.grid().display_offset(), 0);
    wire.drive(&mut terminal, true, Some((CWD, size)));
    let write = wire.last("write", json!({"terminalId":"owned-a","data":"x"}));
    wire.reply(&mut terminal, write, 42, json!({"kind":"written","terminalId":"owned-a"}));
    wire.drive(&mut terminal, true, Some((CWD, size)));
    wire.last("read", json!({"terminalId":"owned-a","after":1}));
}

#[test]
fn large_escaped_paste_frames_preserve_bytes_and_one_write_flight() {
    let (mut terminal, mut wire, size) = opened();
    terminal.current_mut(CWD).unwrap().next_read = Instant::now() + Duration::from_secs(3600);
    let paste = format!("\x1b[200~{}\x1b[201~", "λ🙂\n\r\t\x01\"\\".repeat(100_000));
    assert!(terminal.input(CWD, &paste));
    let mut sent = String::new();
    while !terminal.current(CWD).unwrap().input.is_empty() {
        wire.drive(&mut terminal, true, Some((CWD, size)));
        let index = wire.0.len() - 1;
        let params = &wire.0[index];
        assert_eq!(params["operation"], "write");
        let frame = json!({"kind":"request","id":index as u64 + 1,"method":"business.request","params":params});
        assert!(pion_native_dev::agent_wire::encode(&frame).is_ok());
        sent.push_str(params["args"]["data"].as_str().unwrap());
        wire.drive(&mut terminal, true, Some((CWD, size)));
        assert_eq!(wire.0.len(), index + 1);
        wire.reply(&mut terminal, index, 42, json!({"kind":"written","terminalId":"owned-a"}));
    }
    assert_eq!(sent, paste);
    assert!(wire.0.iter().filter(|r| r["operation"] == "write").count() > 1);
}

#[test]
fn failed_write_keeps_unsent_suffix_without_resending_called_chunk() {
    let (mut terminal, mut wire, size) = opened();
    terminal.current_mut(CWD).unwrap().next_read = Instant::now() + Duration::from_secs(3600);
    let input = "🙂\x01".repeat(400_000);
    assert!(terminal.input(CWD, &input));
    wire.drive(&mut terminal, true, Some((CWD, size)));
    let index = wire.0.len() - 1;
    let called = wire.0[index]["args"]["data"].as_str().unwrap().to_owned();
    wire.reply(&mut terminal, index, 42, json!({"kind":"failed"}));
    let suffix = terminal.current(CWD).unwrap().input.clone();
    assert_eq!(format!("{called}{suffix}"), input);
    assert!(!suffix.is_empty());
    wire.drive(&mut terminal, true, Some((CWD, size)));
    assert_eq!(wire.0.len(), index + 1);
    assert!(terminal.input(CWD, "next"));
    assert_eq!(terminal.current(CWD).unwrap().input, format!("{suffix}next"));
    wire.drive(&mut terminal, true, Some((CWD, size)));
    assert_eq!(wire.0.len(), index + 2);
    assert!(format!("{suffix}next").starts_with(wire.0[index + 1]["args"]["data"].as_str().unwrap()));
}

#[test]
fn read_and_close_failure_allow_explicit_actions_without_busy_retry() {
    let (mut terminal, mut wire, size) = opened();
    wire.drive(&mut terminal, true, Some((CWD, size)));
    let read = wire.0.len() - 1;
    let session = terminal.current_mut(CWD).unwrap();
    assert!(session.vt.output(serde_json::from_value(json!({"kind":"output","terminalId":"owned-a",
        "sequence":1,"reset":true,"exitCode":null,"cursor":null,"data":"kept"})).unwrap()));
    wire.reply(&mut terminal, read, 42, json!({"kind":"failed"}));
    assert_eq!(terminal.current(CWD).unwrap().vt.grid().rows[0][0].c, 'k');
    assert_eq!(terminal.current(CWD).unwrap().notice, Some(READ_FAILED));
    assert!(terminal.accepts_input(CWD));
    wire.drive(&mut terminal, true, Some((CWD, size)));
    assert_eq!(wire.0.len(), read + 1);
    terminal.request_close(CWD);
    wire.drive(&mut terminal, true, Some((CWD, size)));
    let close = wire.0.len() - 1;
    assert_eq!(wire.0[close]["operation"], "close");
    wire.reply(&mut terminal, close, 42, json!({"kind":"failed"}));
    assert!(!terminal.current(CWD).unwrap().vt.closed);
    assert!(terminal.input(CWD, "x"));
    terminal.request_close(CWD);
    wire.drive(&mut terminal, true, Some((CWD, size)));
    assert_eq!(wire.0.last().unwrap()["operation"], "close");
}

#[test]
fn unadmitted_frame_stays_queued_until_explicit_input() {
    let (mut terminal, _, size) = opened();
    terminal.current_mut(CWD).unwrap().next_read = Instant::now() + Duration::from_secs(3600);
    assert!(terminal.input(CWD, "λ\x1b[201~"));
    terminal.drive(true, Some((CWD, size)), Instant::now(), &mut |_| None);
    assert_eq!(terminal.current(CWD).unwrap().input, "λ\x1b[201~");
    let mut wire = Recording::default();
    wire.drive(&mut terminal, true, Some((CWD, size)));
    assert!(wire.0.is_empty());
    assert!(terminal.input(CWD, "next"));
    wire.drive(&mut terminal, true, Some((CWD, size)));
    wire.last("write", json!({"terminalId":"owned-a","data":"λ\x1b[201~next"}));
}

#[test]
fn snapshot_recovers_on_reopen_and_accepts_more_than_legacy_session_limit() {
    let mut terminal = TerminalModel::new(42, true);
    let mut wire = Recording::default();
    let size = Size::bounded(80, 24);
    wire.drive(&mut terminal, true, Some((CWD, size)));
    wire.reply(&mut terminal, 0, 42, json!({"kind":"failed"}));
    wire.drive(&mut terminal, true, Some((CWD, size)));
    assert_eq!(wire.0.len(), 1);
    wire.drive(&mut terminal, false, None);
    wire.drive(&mut terminal, true, Some((CWD, size)));
    let rows: Vec<_> = (0..24).map(|i| json!({"terminalId":format!("owned-{i}"),
        "cwd":format!("/fixture/{i}"),"shell":"fixture","sequence":0,"exitCode":null})).collect();
    assert!(wire.reply(&mut terminal, 1, 42, json!({"kind":"snapshot","available":true,"terminals":rows})));
    assert_eq!(terminal.sessions.len(), 24);
    let s = terminal.sessions.get_mut("owned-0").unwrap();
    s.read_failed = true;
    s.notice = Some(READ_FAILED);
    terminal.enter();
    wire.drive(&mut terminal, true, Some(("/fixture/0", size)));
    let snapshot = wire.0.iter().rposition(|r| r["operation"] == "snapshot").unwrap();
    assert!(wire.reply(&mut terminal, snapshot, 42, json!({"kind":"snapshot","available":true,"terminals":rows})));
    assert!(!terminal.current("/fixture/0").unwrap().read_failed);
}
