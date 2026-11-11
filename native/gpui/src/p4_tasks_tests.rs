use super::*;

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
