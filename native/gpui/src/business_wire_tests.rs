use super::*;
fn scope(epoch: u64, active: bool) -> BusinessScope {
    BusinessScope { target: Some(ConversationTarget::new_session("/project".into())), epoch, selection: 3, active }
}
fn response(request: &BusinessRequest, epoch: u64) -> Response {
    let mut result = request.params.clone(); result["payload"] = json!({"ok":true});
    Response { ticket: request.ticket, connection_epoch: epoch, id: 1, method: AgentMethod::BusinessRequest, result: Ok(result) }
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
fn same_target_new_selection_and_invalid_echo_retire_publication() {
    let mut panel = BusinessPanelState::new("git", Rc::new(Cell::new(0)));
    panel.set_scope(scope(1, true));
    let request = panel.request("snapshot", json!({})).unwrap();
    let mut next = scope(1, true); next.selection += 1; panel.set_scope(next);
    assert!(!panel.receive(&response(&request, 1)).unwrap().current);
    let request = panel.request("snapshot", json!({})).unwrap();
    let mut invalid = response(&request, 1);
    invalid.result.as_mut().unwrap()["intentRevision"] = json!(0);
    let reply = panel.receive(&invalid).unwrap();
    assert!(reply.current && reply.error); assert!(reply.payload.is_null());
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
