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
    terminal.request_open(CWD, size);
    wire.drive(&mut terminal, true, Some((CWD, size)));
    assert_eq!(wire.last("open", json!({"cwd":CWD,"cols":80,"rows":24})), 1);
    assert!(wire.reply(&mut terminal, 1, 42, json!({"kind":"opened","terminal":{
        "terminalId":"owned-a","cwd":CWD,"shell":"fixture","sequence":0,"exitCode":null
    }})));
    (terminal, wire, size)
}

#[test]
fn recording_configuration_and_undispatched_scope_gate() {
    let mut terminal = TerminalModel::new(42, false);
    let mut wire = Recording::default();
    let size = Size::bounded(80, 24);
    terminal.request_open(CWD, size);
    wire.drive(&mut terminal, true, Some((CWD, size)));
    assert!(wire.0.is_empty());

    let mut terminal = TerminalModel::new(42, true);
    wire.drive(&mut terminal, false, None);
    assert!(wire.0.is_empty());
    wire.drive(&mut terminal, true, Some((CWD, size)));
    assert!(wire.reply(&mut terminal, 0, 42, json!({"kind":"snapshot","available":true,"terminals":[]})));
    terminal.request_open(CWD, size);
    terminal.retire_input();
    wire.drive(&mut terminal, true, Some((OTHER, size)));
    wire.drive(&mut terminal, true, Some((CWD, size)));
    assert_eq!(wire.0.len(), 1);
}

#[test]
fn recording_hidden_pull_incremental_input_resize_and_real_close_receipt() {
    let (mut terminal, mut wire, size) = opened();
    terminal.retire_input();
    wire.drive(&mut terminal, false, None);
    let read = wire.last("read", json!({"terminalId":"owned-a","after":0}));
    assert!(wire.reply(&mut terminal, read, 42, json!({"kind":"output","terminalId":"owned-a",
        "sequence":3,"reset":true,"lostOutput":true,"exitCode":null,"cursor":"page-1","data":"\u{1b}[31m"})));
    wire.drive(&mut terminal, true, Some((OTHER, size)));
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
fn recording_natural_exit_drains_final_output_and_never_auto_reopens() {
    let (mut terminal, mut wire, size) = opened();
    wire.drive(&mut terminal, false, None);
    let first = wire.last("read", json!({"terminalId":"owned-a","after":0}));
    assert!(wire.reply(&mut terminal, first, 42, json!({"kind":"output","terminalId":"owned-a",
        "sequence":2,"reset":true,"exitCode":null,"cursor":null,"data":"A"})));
    wire.drive(&mut terminal, true, Some((CWD, size)));
    // The idle rate limit also applies after a successful pull.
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
}
