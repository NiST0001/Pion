use super::*;
use crate::conversation_state::ConversationTarget;
use serde_json::json;

#[test]
fn complete_snapshots_keep_all_tasks_runs_and_tools() {
    let title = "任务".repeat(4097);
    let mut items = vec![json!({"status":"pending", "title":"x"}); 4097];
    items[4096]["title"] = json!(title);
    let projected = tasks(&Value::Array(items)).unwrap();
    assert_eq!(projected.len(), 4097);
    assert_eq!(projected[4096].title, title);

    let tool = json!({"name":"read", "state":"completed"});
    let run = json!({"id":"run", "state":"completed", "tools":vec![tool; 201]});
    let projected = runs(&Value::Array(vec![run; 51])).unwrap();
    assert_eq!(projected.len(), 51);
    assert_eq!(projected[50].tools.len(), 201);
}

// These regressions drive the retained data without opening a GPUI window.
#[test]
fn snapshot_and_child_list_reject_foreign_owner_and_preserve_deadline() {
    let scope = BusinessScope {
        target: Some(ConversationTarget::new_session("/p".into())),
        epoch: 1,
        selection: 2,
        active: true,
    };
    let source =
        json!({"cwd":"/p", "sessionPath":null, "sessionId":null, "backendId":"b", "revision":1});
    let mut state = TaskState::default();
    assert!(state.snapshot(&scope, &json!({"scope":source, "runs":[], "runsState":"available", "taskState":"available", "tasks":[]})));
    let mut list = json!({"scope":source, "readOnly":true, "revision":1, "sessions":[{"backendId":"b", "cwd":"/p", "parentSessionPath":null, "parentSessionId":null, "id":"c", "name":"n", "status":"completed", "revision":1, "runtimeId":"r", "parentToolCallId":"t", "truncated":false, "retentionRemainingMs":1000}]});
    let start = Instant::now();
    assert!(state.child_list(&scope, &list, start));
    let deadline = state.children[0].deadline;
    list["revision"] = json!(2);
    assert!(state.child_list(&scope, &list, start + Duration::from_millis(500)));
    assert_eq!(state.children[0].deadline, deadline);
    let foreign = BusinessScope {
        selection: 3,
        ..scope.clone()
    };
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
    ]))
    .unwrap();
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

#[test]
fn only_accepted_live_snapshot_marks_empty_data_unavailable() {
    let scope = BusinessScope {
        target: Some(ConversationTarget::new_session("/p".into())),
        epoch: 1,
        selection: 2,
        active: true,
    };
    let snapshot = json!({
        "scope": {"cwd":"/p", "sessionPath":null, "sessionId":null, "backendId":"b", "revision":1},
        "taskState":"unavailable", "runsState":"unavailable", "runs":[]
    });
    let mut state = TaskState::default();
    assert_eq!((state.live_task_note(), state.run_window_note()), (None, None));

    assert!(state.snapshot(&scope, &snapshot));
    assert_eq!(state.live_task_note(), Some("任务数据不可用"));
    assert_eq!(state.run_window_note(), Some("运行数据不可用"));

    state.suspend_live();
    assert_eq!((state.live_task_note(), state.run_window_note()), (None, None));
}

#[test]
fn history_snapshot_never_replaces_live_tasks_or_enables_live_details() {
    let mut target = ConversationTarget::new_session("/p".into());
    target.session_path = Some("/s".into());
    target.session_id = Some("s".into());
    let scope = BusinessScope {
        target: Some(target),
        epoch: 1,
        selection: 2,
        active: true,
    };
    let source =
        json!({"cwd":"/p", "sessionPath":"/s", "sessionId":"s", "backendId":"b", "revision":1});
    let mut state = TaskState::default();
    assert!(state.snapshot(&scope, &json!({"scope":source, "runs":[], "runsState":"available", "taskState":"available", "tasks":[{"title":"live","status":"in_progress"}]})));
    let receipt = json!({"status":"persisted-display", "taskState":"unavailable", "runsState":"unavailable", "childrenState":"unavailable", "persistedDisplay":{
        "status":"persisted-display", "target":{"cwd":"/p", "sessionPath":"/s", "sessionId":"s", "selectionRevision":2},
        "sourceRevision":format!("nh1:{}", "a".repeat(64)), "leafId":"leaf", "tasks":[{"title":"archive", "status":"completed", "description":"recorded detail"}]
    }});
    assert!(state.persisted_snapshot(&scope, &receipt));
    assert!(state.task_unknown && state.runs_unknown);
    assert_eq!(state.live_task_note(), Some("既有快照"));
    assert_eq!(state.run_window_note(), None);
    let live = &state.tasks.as_ref().unwrap()[0];
    assert_eq!(live.title, "live");
    assert_eq!(task_status(&live.state), "进行中");
    let (revision, leaf) = state.persisted_receipt.as_ref().unwrap();
    assert_eq!(Some(revision.as_str()), receipt["persistedDisplay"]["sourceRevision"].as_str());
    assert_eq!(leaf.as_deref(), Some("leaf"));
    assert_eq!(
        state.persisted_tasks.as_ref().unwrap()[0]
            .description
            .as_deref(),
        Some("recorded detail")
    );
    assert!(Read::Run("r".into()).args(state.scope.as_ref(), scope.selection).is_none());
    let next = json!({"scope":source, "runs":[], "runsState":"unavailable", "taskState":"available", "tasks":[]});
    assert!(state.snapshot(&scope, &next));
    assert_eq!(state.live_task_note(), None);
    assert_eq!(state.run_window_note(), Some("运行数据不可用"));
    assert!(state.tasks.as_ref().unwrap().is_empty());
    assert_eq!(state.persisted_tasks.as_ref().unwrap()[0].title, "archive");
}

#[test]
fn child_detail_requires_exact_read_only_source_and_nonrenewed_deadline() {
    let scope = BusinessScope {
        target: Some(ConversationTarget::new_session("/p".into())),
        epoch: 1,
        selection: 2,
        active: true,
    };
    let source =
        json!({"cwd":"/p", "sessionPath":null, "sessionId":null, "backendId":"b", "revision":1});
    let snapshot = json!({"scope":source, "runs":[], "runsState":"available", "taskState":"available", "tasks":[]});
    let summary = json!({"backendId":"b", "cwd":"/p", "parentSessionPath":null, "parentSessionId":null, "id":"c", "name":"n", "status":"completed", "revision":1, "runtimeId":"r", "parentToolCallId":"t", "truncated":false, "retentionRemainingMs":1000});
    let list = json!({"scope":source, "readOnly":true, "revision":1, "sessions":[summary]});
    let start = Instant::now();
    let mut state = TaskState::default();
    assert!(state.snapshot(&scope, &snapshot));
    assert!(state.child_list(&scope, &list, start));
    state.suspend_live();
    assert!(state.snapshot(&scope, &snapshot));
    assert!(state.child_list(&scope, &list, start + Duration::from_millis(500)));
    let requested = state.children[0].clone();
    assert_eq!(
        Read::Child(requested.clone()).args(state.scope.as_ref(), scope.selection),
        Some(json!({"id":"c", "backendId":"b", "revision":1}))
    );
    let mut detail = json!({"scope":source, "readOnly":true, "session":summary});
    detail["session"]["rows"] = json!([{"id":"1", "kind":"tool", "text":"[link](https://example.test)", "toolName":"read", "state":"completed"}]);
    let projection = state
        .child_detail(&scope, &detail, &requested, start)
        .unwrap();
    assert_eq!(projection.rows[0].text, "[link](https://example.test)");
    assert!(
        state
            .child_detail(&scope, &detail, &requested, start + Duration::from_secs(1))
            .is_none()
    );
    detail["session"]["parentToolCallId"] = json!("foreign");
    assert!(
        state
            .child_detail(&scope, &detail, &requested, start)
            .is_none()
    );
    detail["session"]["parentToolCallId"] = json!("t");
    detail["readOnly"] = json!(false);
    assert!(
        state
            .child_detail(&scope, &detail, &requested, start)
            .is_none()
    );
}
