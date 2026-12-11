use super::*;
fn scope(epoch: u64, active: bool) -> BusinessScope {
    BusinessScope { target: Some(ConversationTarget::new_session("/project".into())), epoch, selection: 3, active }
}
fn response(request: &BusinessRequest, epoch: u64) -> Response {
    let mut result = request.params.clone(); result["payload"] = json!({"ok":true});
    Response { ticket: request.ticket, connection_epoch: epoch, id: 1, method: AgentMethod::BusinessRequest, result: Ok(result) }
}
#[test]
fn latest_read_plan_survives_old_and_current_failures() {
    let mut state = BusinessPanelState::new("models", Rc::new(Cell::new(0)));
    state.set_scope(scope(2, true));
    let mut reads = PanelReadQueue::new();
    reads.restart([("old", json!({}))]);
    let old = reads.next(&mut state).unwrap();
    reads.restart([("new", json!({})), ("last", json!({}))]);
    assert!(reads.next(&mut state).is_none());
    state.rejected(old.ticket);
    assert!(!reads.settled(false));
    let new = reads.next(&mut state).unwrap();
    assert_eq!(new.params["operation"], "new");
    state.rejected(new.ticket);
    assert!(reads.settled(false));
    let last = reads.next(&mut state).unwrap();
    assert_eq!(last.params["operation"], "last");
    state.rejected(last.ticket);
    assert!(reads.settled(false));
    assert!(reads.is_empty());
}
#[test]
fn global_read_needs_owner_and_no_session_selection() {
    let mut state = BusinessPanelState::new("capabilities", Rc::new(Cell::new(0)));
    state.set_scope(BusinessScope { target: None, epoch: 2, selection: 0, active: true });
    assert_eq!(state.request("question.get", json!({})).unwrap().params["target"], Value::Null);
}
#[test]
fn shared_tickets_and_explicit_reads_only() {
    let tickets = Rc::new(Cell::new(5));
    let mut models = BusinessPanelState::new("models", tickets.clone());
    let mut git = BusinessPanelState::new("git", tickets.clone());
    assert_eq!(tickets.get(), 5);
    assert!(models.request("snapshot", json!({})).is_none());
    models.set_scope(scope(1, true)); git.set_scope(scope(1, true));
    assert_eq!(tickets.get(), 5);
    let a = models.request("snapshot", json!({})).unwrap();
    let b = git.request("snapshot", json!({})).unwrap();
    assert_eq!((a.ticket, b.ticket), (6, 7));
    assert_eq!(a.params["intentRevision"], a.ticket);
    assert_eq!(b.params["intentRevision"], b.ticket);
    assert!(models.busy()); assert!(models.can_dispatch(&a));
    assert!(models.request("snapshot", json!({})).is_none());
}
#[test]
fn hidden_panes_drain_without_publication_or_timeout_release() {
    let mut panel = BusinessPanelState::new("models", Rc::new(Cell::new(0)));
    panel.set_scope(scope(2, true));
    let request = panel.request("snapshot", json!({})).unwrap();
    panel.set_scope(scope(2, false));
    assert!(!panel.can_dispatch(&request));
    panel.set_scope(scope(2, true));
    assert!(!panel.can_dispatch(&request)); // same-value hide/reopen retains retirement
    panel.set_scope(scope(2, false));
    assert!(panel.busy());
    assert!(panel.receive(&response(&request, 1)).is_none());
    assert!(panel.busy());
    panel.owner_closed(1); assert!(panel.busy());
    let reply = panel.receive(&response(&request, 2)).unwrap();
    assert!(!reply.current); assert!(!reply.error); assert!(!panel.busy());
    panel.set_scope(scope(2, true));
    let next = panel.request("snapshot", json!({})).unwrap();
    assert!(next.ticket > request.ticket);
    panel.owner_closed(2); assert!(!panel.busy());
}
#[test]
fn same_target_new_selection_retires_publication_without_strict_echo_matching() {
    let mut panel = BusinessPanelState::new("git", Rc::new(Cell::new(0)));
    panel.set_scope(scope(1, true));
    let request = panel.request("snapshot", json!({})).unwrap();
    let mut next = scope(1, true); next.selection += 1; panel.set_scope(next);
    assert!(!panel.receive(&response(&request, 1)).unwrap().current);
    let request = panel.request("snapshot", json!({})).unwrap();
    let mut extended = response(&request, 1);
    extended.result.as_mut().unwrap()["intentRevision"] = json!(0);
    extended.result.as_mut().unwrap()["future"] = json!(true);
    let reply = panel.receive(&extended).unwrap();
    assert!(reply.current && !reply.error); assert_eq!(reply.payload, json!({"ok":true}));
}
#[test]
fn same_domain_panels_share_frame_highwater_without_resetting_local_aba() {
    let tickets = Rc::new(Cell::new(80));
    let mut first = BusinessPanelState::new("models", tickets.clone());
    let mut second = BusinessPanelState::new("models", tickets);
    first.set_scope(scope(1, true)); second.set_scope(scope(1, true));
    let a = first.request("snapshot", json!({})).unwrap();
    let b = second.request("authState", json!({})).unwrap();
    assert_eq!(a.params["intentRevision"], 81);
    assert_eq!(b.params["intentRevision"], 82);
    assert_eq!(first.revision, second.revision);
    first.set_scope(scope(1, false)); first.set_scope(scope(1, true));
    assert!(!first.can_dispatch(&a));
    assert!(second.can_dispatch(&b));
    assert!(!first.receive(&response(&a, 1)).unwrap().current);
    assert!(second.receive(&response(&b, 1)).unwrap().current);
}
