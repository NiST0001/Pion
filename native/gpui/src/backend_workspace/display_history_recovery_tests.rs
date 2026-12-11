use super::*;
use pion_native_dev::{agent_wire::Response, history_browser::HistoryTarget};
use serde_json::json;

#[test]
fn display_refresh_preserves_source_rail_and_rows_through_failure_and_retires_old_scope() {
    let target = HistoryTarget { cwd: "/work".into(), session_path: "/sdk/a.jsonl".into(), session_id: "a".into() };
    let mut browser = HistoryBrowser::new_complete(target.clone(), 1, 1).unwrap();
    let initial = browser.begin(HistoryAction::Latest, 1).unwrap();
    let rows: Vec<_> = (0..4).map(|i| json!({"type":"message","id":format!("user-{i}"),
        "message":{"role":"user","content":format!("Row {i}")}})).collect();
    assert!(browser.receive(Response { connection_epoch: 1, id: 1, ticket: 1, method: initial.method,
        result: Ok(json!({"target":initial.params["target"],"sourceRevision":"r1",
            "transfer":{"snapshotId":"history-11111111-1111-4111-8111-111111111111","baseRevision":null,
                "prefix":0,"offset":0,"next":4,"total":4,"done":true},
            "page":{"entries":rows,"toolResults":[],"start":0,"end":4,"total":4,"leafId":"user-3","mode":"build"}})) }));
    let mut navigation = HistoryNavigation::default();
    navigation.synchronize(1, true);
    let source = browser.source_revision().unwrap().to_owned();
    let rail = navigation.rail(&browser, 1).unwrap();
    let refresh = browser.begin(HistoryAction::Refresh { entry_id: "user-1".into() }, 2).unwrap();
    assert_eq!(browser.source_revision(), Some(source.as_str()));
    assert_eq!(browser.entries().len(), 4);
    let pending = navigation.rail(&browser, 1).unwrap();
    assert_eq!(pending.ticket, rail.ticket);
    assert_eq!(pending.display_ticket, rail.display_ticket);
    assert!(Arc::ptr_eq(&pending.index.landmarks, &rail.index.landmarks));
    assert!(!pending.busy);
    let old_work = browser.take_response_work();
    let mut other = HistoryBrowser::new_complete(target, 1, 2).unwrap();
    assert!(!other.accepts_work(refresh.ticket));
    assert!(!other.adopt_context_preview(refresh.ticket, &old_work));
    assert!(!browser.receive(Response { connection_epoch: 1, id: refresh.ticket, ticket: refresh.ticket,
        method: refresh.method, result: Err("operation-failed".into()) }));
    assert_eq!(browser.source_revision(), Some(source.as_str()));
    assert_eq!(browser.entries().len(), 4);
    assert!(!browser.pending());
    let failed = navigation.rail(&browser, 1).unwrap();
    assert_eq!(failed.ticket, rail.ticket);
    assert_eq!(failed.display_ticket, rail.display_ticket);
    navigation.synchronize(2, true);
    assert!(navigation.rail(&browser, 1).is_none());
}
