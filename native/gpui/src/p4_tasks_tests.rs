use super::*;
use serde_json::json;
use crate::conversation_state::ConversationTarget;

// The former GPUI surface has exited; these tests cover only retained data.
#[test]
fn snapshot_and_child_list_reject_foreign_owner_and_preserve_deadline() {
    let scope = BusinessScope { target: Some(ConversationTarget::new_session("/p".into())), epoch: 1, selection: 2, active: true };
    let source = json!({"cwd":"/p", "sessionPath":null, "sessionId":null, "backendId":"b", "revision":1});
    let mut state = TaskState::default();
    assert!(state.snapshot(&scope, &json!({"scope":source, "runs":[], "runsState":"available", "taskState":"available", "tasks":[]})));
    let mut list = json!({"scope":source, "readOnly":true, "revision":1, "sessions":[{"backendId":"b", "cwd":"/p", "parentSessionPath":null, "parentSessionId":null, "id":"c", "name":"n", "status":"completed", "revision":1, "runtimeId":"r", "parentToolCallId":"t", "truncated":false, "retentionRemainingMs":1000}]});
    let start = Instant::now();
    assert!(state.child_list(&scope, &list, start));
    let deadline = state.children[0].deadline;
    list["revision"] = json!(2);
    assert!(state.child_list(&scope, &list, start + Duration::from_millis(500)));
    assert_eq!(state.children[0].deadline, deadline);
    let foreign = BusinessScope { selection: 3, ..scope.clone() };
    assert!(!state.child_list(&foreign, &list, start));
    list["sessions"][0]["runtimeId"] = json!("other");
    assert!(!state.child_list(&scope, &list, start));
    assert_eq!(state.children[0].runtime, "r");
}

#[test]
fn display_tasks_accept_explicit_clear_and_preserve_complete_status() {
    assert!(tasks(&json!([])).unwrap().is_empty());
    let parsed = tasks(&json!([
        {"title":"pending", "status":"pending"},
        {"title":"done", "status":"completed"}
    ])).unwrap();
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[1].state, "completed");
    assert!(tasks(&json!([{"title":"unknown", "status":"invented"}])).is_none());
    assert!(tasks(&Value::Null).is_none());
}

#[test]
fn run_usage_unknown_is_preserved() {
    let parsed = runs(&json!([{"id":"run", "state":"completed", "usage":{}, "tools":[]}])).unwrap();
    assert_eq!(parsed[0].total, None);
    assert_eq!(runs(&json!([])).unwrap().len(), 0);
    assert!(runs(&Value::Null).is_none());
}
