use super::*;
use serde_json::json;

fn commit(id: &str, parents: &[&str]) -> Commit {
    Commit {
        hash: id.repeat(40), parents: parents.iter().map(|p| p.repeat(40)).collect(),
        subject: String::new(), author: String::new(), authored_at: "2026-01-01T00:00:00Z".into(),
    }
}
fn page(commits: Vec<Commit>, next_cursor: Option<Cursor>) -> HistoryPage {
    HistoryPage {
        root: "/fixture".into(), revision: "e".repeat(64), head: Some("a".repeat(40)),
        current_branch: Some("main".into()), commits, refs: vec![], next_cursor,
    }
}
fn next() -> Cursor { Cursor { revision: "e".repeat(64), offset: PAGE_SIZE as u64 } }
fn first() -> HistoryPage {
    let mut newer = vec![commit("a", &["b", "c"])];
    newer.extend((0..PAGE_SIZE - 1).map(|i| Commit { hash: format!("d{i:039x}"), ..commit("d", &[]) }));
    page(newer, Some(next()))
}

#[test]
fn append_resolves_exact_parent_targets_and_keeps_old_selection_and_lanes() {
    let mut view = ViewedHistory::default();
    assert_eq!(view.publish(first(), None), Some(Publication::Replace));
    assert!(view.graph.rows[0].on_branch);
    assert!(!view.graph.rows[1].on_branch);
    assert_eq!(view.graph.rows[1].branch_target.as_deref(), Some("b".repeat(40).as_str()));
    assert!(view.select(74));
    let selected = view.selected().unwrap().hash.clone();
    assert_eq!(view.target(&"b".repeat(40)), Target::PendingPage);
    let older = page(vec![commit("b", &["d"]), commit("c", &["d"]), commit("d", &["f"])], None);
    assert_eq!(view.publish(older, Some(&next())), Some(Publication::KeepPosition));
    assert_eq!(view.graph.rows[PAGE_SIZE..].iter().map(|r| r.on_branch).collect::<Vec<_>>(), [true, false, true]);
    assert_eq!(view.selected_index(), Some(74));
    assert_eq!(view.selected().unwrap().hash, selected);
    assert_eq!(view.target(&"b".repeat(40)), Target::Loaded(PAGE_SIZE));
    assert_eq!(view.target(&"f".repeat(40)), Target::OutsideView);
    assert_eq!(view.graph.rows[PAGE_SIZE..].iter().map(|r| r.lane).collect::<Vec<_>>(), vec![0, 1, 0]);
    assert!(view.graph.rows[PAGE_SIZE + 1].edges.iter().any(|e| matches!(e, Edge::Parent { from: 1, to: 0, .. })));
    assert!(view.graph.rows[PAGE_SIZE + 2].edges.iter().any(|e| matches!(e, Edge::Boundary)));
    assert_eq!(view.publish(first(), None), Some(Publication::KeepPosition));
    assert_eq!(view.page.as_ref().unwrap().commits.len(), PAGE_SIZE + 3);
}

#[test]
fn detached_head_does_not_illuminate_an_unrelated_branch() {
    let mut view = ViewedHistory::default();
    let mut data = first();
    data.current_branch = None;
    view.publish(data, None).unwrap();
    assert!(view.graph.rows.iter().all(|row| !row.on_branch && row.branch_target.is_none()));
}

#[test]
fn continuation_uses_graph_identity_independent_of_compatibility_source() {
    let args = json!({"cursor": next()});
    let mut reply = json!({
        "root": "/fixture", "stamp": "legacy-stamp", "revision": "e".repeat(64),
        "snapshotId": "changed-workspace-snapshot",
        "page": {"root": "/fixture", "revision": "e".repeat(64), "head": "a".repeat(40),
            "currentBranch": "main", "refs": [], "nextCursor": null,
            "commits": [{"hash": "b".repeat(40), "parents": [], "subject": "", "author": "",
                "authoredAt": "2026-01-01T00:00:00Z"}]}
    });
    for (field, invalid) in [("root", json!("/other")), ("revision", json!("f".repeat(64)))] {
        let original = std::mem::replace(&mut reply["page"][field], invalid);
        assert!(HistoryPage::parse_reply(reply.clone(), &args, "/fixture").is_none(), "{field}");
        reply["page"][field] = original;
    }
    let (older, cursor) = HistoryPage::parse_reply(reply, &args, "/fixture").unwrap();
    let mut view = ViewedHistory::default();
    view.publish(first(), None).unwrap();
    assert_eq!(view.publish(older, cursor.as_ref()), Some(Publication::KeepPosition));
    assert_eq!(view.target(&"b".repeat(40)), Target::Loaded(PAGE_SIZE));
}

#[test]
fn bad_continuations_leave_the_snapshot_untouched() {
    let mut view = ViewedHistory::default();
    view.publish(first(), None).unwrap();
    for invalid in [page(vec![commit("a", &[])], None), page(vec![commit("b", &["a"])], None)] {
        assert_eq!(view.publish(invalid, Some(&next())), None);
    }
    let mut changed = page(vec![commit("b", &[])], None);
    changed.head = Some("b".repeat(40));
    assert_eq!(view.publish(changed, Some(&next())), None);
    let mut changed = page(vec![commit("b", &[])], None);
    changed.refs.push(Reference { name: "v1".into(), full_name: "refs/tags/v1".into(),
        hash: "b".repeat(40), kind: RefKind::Tag });
    assert_eq!(view.publish(changed, Some(&next())), None);
    assert_eq!(view.publish(page(vec![commit("b", &[])], None), Some(&Cursor {
        offset: next().offset + 1, ..next()
    })), None);
    let mut impostor = first();
    impostor.commits[0].subject = "different".into();
    assert_eq!(view.publish(impostor, None), None);
    assert_eq!(view.page.as_ref().unwrap().commits.len(), PAGE_SIZE);
    assert_eq!(view.graph.rows.len(), PAGE_SIZE);
    assert_eq!(view.target(&"b".repeat(40)), Target::PendingPage);
}

#[test]
fn keyboard_stays_inside_loaded_rows_and_refresh_anchor_keeps_fractional_offset() {
    assert_eq!(HistoryKey::End.target(None, 0), None);
    assert_eq!(HistoryKey::Up.target(Some(0), 3), Some(0));
    assert_eq!(HistoryKey::Down.target(None, 3), Some(0));
    assert_eq!(HistoryKey::Down.target(Some(2), 3), Some(2));
    assert_eq!(HistoryKey::Home.target(Some(1), 3), Some(0));
    assert_eq!(HistoryKey::End.target(Some(0), 3), Some(2));
    assert_eq!(HistoryKey::Enter.target(Some(1), 3), Some(1));
    assert!(HistoryKey::parse("tab").is_none());
    assert_eq!(reading_row(-ROW * 2. - 3.5, 3), Some((2, 3.5)));
    assert_eq!(reading_row(-ROW * 3., 3), None);
}
