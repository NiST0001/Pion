use super::*;
use pion_native_dev::agent_wire::Response;

fn project(cwd: &str) -> Value { json!({"kind":"project","cwd":cwd,"name":"同名"}) }
fn tree(project_cwd: &str, cwd: &str) -> Value {
    json!({"kind":"worktree","projectCwd":project_cwd,"cwd":cwd,"name":"main"})
}
fn row(cwd: &str, n: u64) -> Value {
    json!({"kind":"session","cwd":cwd,"path":format!("/opaque/log.{n}.jsonl"),"id":"sdk-exact-id","label":"同名会话"})
}
fn reply(epoch: u64, ticket: u64, generation: u64, offset: u64, next: Option<u64>, items: Vec<Value>) -> OwnerEvent {
    OwnerEvent::Response(Response { connection_epoch: epoch, ticket, id: 1, method: AgentMethod::ProjectCatalog,
        result: Ok(json!({"generation":generation,"offset":offset,"nextOffset":next,"items":items})) })
}
fn start() -> (CatalogReader, Cell<u64>) {
    (CatalogReader { epoch: Some(7), enabled: true, ..Default::default() }, Cell::new(18))
}
fn send(reader: &mut CatalogReader, tickets: &Cell<u64>, generation: u64, offset: u64) {
    let expected_ticket = tickets.get() + 1;
    let admitted = Cell::new(false);
    reader.submit(tickets, |params, ticket| {
        assert_eq!(ticket, expected_ticket);
        assert_eq!(params, json!({"generation":generation,"offset":offset}));
        admitted.set(true);
        Ok(())
    });
    assert!(admitted.get());
}

#[test]
fn scoped_list_and_first_send_survive_an_older_scan_until_real_removal() {
    let (mut reader, tickets) = start();
    send(&mut reader, &tickets, 19, 0);
    reader.observe(&reply(7, 19, 19, 0, Some(3), vec![project("/p"), tree("/p", "/p"), row("/p", 1)]));
    let mut bound = reader.snapshot().unwrap().projects[0].branches[0].sessions[0].clone();
    bound.target.session_path = Some("/opaque/new.jsonl".into());
    bound.target.session_id = Some("allocated".into());
    bound.route = "local-draft:12345678-1234-4abc-8def-1234567890ab".into();
    bound.label = "新标题".into();
    reader.put_session(bound.clone());
    assert!(reader.contains(&bound.target));
    let rows = reader.snapshot().unwrap().projects[0].branches[0].sessions.clone();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0], bound);
    reader.replace_sessions("/p", vec![bound.clone()]);
    send(&mut reader, &tickets, 19, 3);
    reader.observe(&reply(7, 20, 19, 3, None, vec![row("/p", 1)]));
    assert_eq!(reader.snapshot().unwrap().projects[0].branches[0].sessions, [bound.clone()]);
    assert!(!reader.disproves(&bound.target, 19));
    reader.refresh();
    send(&mut reader, &tickets, 21, 0);
    reader.observe(&reply(7, 21, 21, 0, None, vec![project("/p"), tree("/p", "/p")]));
    assert!(reader.disproves(&bound.target, 19));
}

#[test]
fn adopted_pages_journal_only_real_changes_including_old_rows_and_terminal() {
    let (mut reader, tickets) = start();
    let mut offset = 0;
    let mut touched = 0;
    for p in 0..1000 {
        let cwd = format!("/fixture/source-{p}");
        let mut items = vec![project(&cwd), tree(&cwd, &cwd)];
        let mut session = row(&cwd, p);
        session["label"] = json!(format!("row {p}"));
        items.push(session);
        for item in items {
            send(&mut reader, &tickets, 19, offset);
            assert!(reader.observe(&reply(7, tickets.get(), 19, offset, Some(offset + 1), vec![item])));
            offset += 1;
        }
        let diff = reader.take_diff();
        assert_eq!(diff.projects, [p as usize].into());
        assert_eq!(diff.added_cwds, [cwd].into());
        assert_eq!(diff.branches, [((p as usize, 0), [0].into())].into());
        touched += diff.branches.values().map(HashSet::len).sum::<usize>();
    }
    assert_eq!(touched, 1000);
    send(&mut reader, &tickets, 19, offset);
    let mut changed = row("/fixture/source-0", 0);
    changed["label"] = json!("changed old row");
    assert!(reader.observe(&reply(7, tickets.get(), 19, offset, Some(offset + 2),
        vec![changed, row("/fixture/source-0", 1000)])));
    offset += 2;
    assert_eq!(reader.take_diff().branches, [((0, 0), [0, 1].into())].into());
    send(&mut reader, &tickets, 19, offset);
    assert!(reader.observe(&reply(7, tickets.get(), 19, offset, None, vec![])));
    assert!(reader.take_diff().reconcile);
    assert_eq!(reader.snapshot().unwrap().projects.len(), 1000);
}

#[test]
fn startup_catalog_keeps_order_empty_directories_and_foreign_sessions_across_many_pages() {
    let (mut reader, tickets) = start();
    assert_eq!(reader.notice(), None);
    send(&mut reader, &tickets, 19, 0);
    assert_eq!(reader.notice(), None);
    let mut first = vec![project("/startup"), tree("/startup", "/startup")];
    first.extend((0..19).map(|n| row("/startup", n)));
    first.extend([project("/other"), tree("/other", "/other"),
        tree("/other", "/external-tree"), project("/empty"), tree("/empty", "/empty")]);
    let start = first.len() as u64;
    assert!(reader.observe(&reply(7, 19, 19, 0, Some(start), first)));
    assert_eq!(reader.notice(), None);
    assert_eq!(reader.snapshot().unwrap().projects.len(), 3);
    for i in 0..140 {
        let offset = start + i;
        send(&mut reader, &tickets, 19, offset);
        assert!(reader.observe(&reply(7, tickets.get(), 19, offset,
            Some(offset + 1), vec![row("/external-tree", 100 + i)])));
    }
    send(&mut reader, &tickets, 19, start + 140);
    assert!(reader.observe(&reply(7, tickets.get(), 19, start + 140, None, vec![])));
    let projects = &reader.snapshot().unwrap().projects;
    assert_eq!(projects.iter().map(|p| p.cwd.as_str()).collect::<Vec<_>>(), ["/startup", "/other", "/empty"]);
    assert_eq!(projects[0].branches[0].sessions.len(), 19);
    assert_eq!(projects[1].branches[1].sessions.len(), 140);
    assert!(projects[2].branches[0].sessions.is_empty());
    let target = &projects[1].branches[1].sessions[139].target;
    assert!(reader.contains(target));
    assert!(!reader.contains(&ConversationTarget { cwd: "/startup".into(), ..target.clone() }));
    assert_eq!(reader.revision(), 142);
    assert_eq!(reader.generation(), 19);
}

#[test]
fn refresh_waits_for_original_settlement_and_retire_gates_navigation() {
    let (mut reader, tickets) = start();
    send(&mut reader, &tickets, 19, 0);
    reader.refresh();
    let page = |epoch, ticket| reply(epoch, ticket, 19, 0, None, vec![project("/old")]);
    assert!(!reader.observe(&page(6, 19)));
    assert!(!reader.observe(&page(7, 18)));
    assert!(!reader.observe(&OwnerEvent::Response(Response { connection_epoch: 7, ticket: 19,
        id: 1, method: AgentMethod::Sessions, result: Ok(Value::Null) })));
    assert!(!reader.submit(&tickets, |_, _| panic!("original page still in flight")));
    assert!(!reader.observe(&page(7, 19)));
    send(&mut reader, &tickets, 20, 0);
    assert!(reader.observe(&reply(7, 20, 20, 0, None, vec![project("/p"), tree("/p", "/p"), row("/p", 4)])));
    let good = reader.snapshot().unwrap().clone();
    let target = &good.projects[0].branches[0].sessions[0].target;
    assert!(reader.contains(target));
    let rename = |connection_epoch| OwnerEvent::Domain(Incoming::Event {
        connection_epoch, sequence: 5, channel: "pion:agent-event".into(),
        value: json!({"type":"session_info_changed","name":"自动标题"}),
    });
    reader.observe(&rename(6));
    assert!(!reader.submit(&tickets, |_, _| panic!("foreign connection")));
    reader.observe(&rename(7));
    assert_eq!(reader.notice(), None);
    assert_eq!(reader.snapshot(), Some(&good));
    assert!(reader.contains(target) && !reader.disproves(target, 20));
    send(&mut reader, &tickets, 21, 0);
    assert_eq!(reader.notice(), None);
    assert_eq!(reader.snapshot(), Some(&good));
    assert!(reader.contains(target) && !reader.disproves(target, 20));
    reader.retire();
    assert!(!reader.contains(target));
    assert_eq!(reader.notice(), Some(RETIRED));
    assert!(!reader.observe(&OwnerEvent::Closed { epoch: 6 }));
    assert!(reader.pending.is_some());
    assert!(!reader.observe(&reply(7, 21, 21, 0, None, vec![])));
    assert!(reader.pending.is_none());
    assert_eq!(reader.revision(), 1);
}

#[test]
fn first_read_failure_keeps_its_notice_until_explicit_refresh() {
    let (mut reader, tickets) = start();
    send(&mut reader, &tickets, 19, 0);
    assert!(reader.observe(&OwnerEvent::Rejected { ticket: 19 }));
    assert!(reader.snapshot().is_none());
    assert_eq!(reader.notice(), Some(FAILED));
    assert!(!reader.submit(&tickets, |_, _| panic!("failed read must await refresh")));
    reader.refresh();
    assert_eq!(reader.notice(), None);
    send(&mut reader, &tickets, 20, 0);
}

#[test]
fn malformed_or_wrong_ownership_never_replaces_last_good_but_local_failure_is_marked() {
    let (mut reader, tickets) = start();
    send(&mut reader, &tickets, 19, 0);
    let items = || vec![project("/p"), tree("/p", "/p"), row("/p", 4), project("/q"), tree("/q", "/q")];
    assert!(reader.observe(&reply(7, 19, 19, 0, None, items())));
    let good = reader.snapshot().unwrap().clone();
    let target = &good.projects[0].branches[0].sessions[0].target;
    for (generation_delta, offset, next, bad) in [
        (1, 0, None, items()),
        (0, 1, None, items()),
        (0, 0, Some(1), vec![]),
        (0, 0, Some(1), items()),
        (0, 0, None, vec![row("/foreign", 5)]),
    ] {
        reader.refresh();
        let generation = tickets.get() + 1;
        send(&mut reader, &tickets, generation, 0);
        assert!(reader.observe(&reply(7, generation, generation + generation_delta, offset, next, bad)));
        assert_eq!(reader.snapshot(), Some(&good));
        assert_eq!(reader.notice(), Some(STALE));
        assert!(reader.contains(target) && !reader.disproves(target, 19));
        assert_eq!(reader.revision(), 1);
    }
    reader.refresh();
    let generation = tickets.get() + 1;
    send(&mut reader, &tickets, generation, 0);
    let partial = [items(), vec![json!({"kind":"unavailable","cwd":"/p"}),
        json!({"kind":"topologyUnavailable","cwd":"/q"}), row("/q", 9), tree("/q", "/foreign"), row("/foreign", 10)]].concat();
    assert!(reader.observe(&reply(7, generation, generation, 0, None, partial)));
    assert_eq!(reader.revision(), 2);
    assert_eq!(reader.notice(), Some(PARTIAL));
    assert!(reader.contains(target) && !reader.disproves(target, 19));
    let snapshot = reader.snapshot().unwrap();
    assert!(snapshot.projects[0].branches[0].unavailable);
    assert!(snapshot.projects[1].topology_unavailable);
    assert!(reader.contains(&snapshot.projects[1].branches[0].sessions[0].target));
    let foreign = &snapshot.projects[1].branches[1].sessions[0].target;
    assert!(reader.contains(foreign));
    assert_eq!(reader.session(foreign).unwrap().target, *foreign);
}

#[test]
fn byte_packed_pages_update_exact_rows_and_finalize_recent_order() {
    let (mut reader, tickets) = start();
    send(&mut reader, &tickets, 19, 0);
    let mut items = vec![project("/p"), tree("/p", "/p")];
    items.extend((0..700).map(|n| row("/p", n)));
    items[2]["extraMetadata"] = json!(true);
    let next = items.len() as u64;
    assert!(reader.observe(&reply(7, 19, 19, 0, Some(next), items)));
    let target = reader.snapshot().unwrap().projects[0].branches[0].sessions[0].target.clone();
    assert!(reader.contains(&target));
    reader.enabled = false;
    assert!(reader.contains(&target));
    send(&mut reader, &tickets, 19, next);
    let mut updated = row("/p", 0);
    updated["label"] = json!("final label");
    updated["mtime"] = json!(20.);
    updated["totalTokens"] = json!(70);
    let mut newer = row("/p", 1);
    newer["mtime"] = json!(30.);
    assert!(reader.observe(&reply(7, tickets.get(), 19, next, None, vec![updated, newer])));
    let rows = &reader.snapshot().unwrap().projects[0].branches[0].sessions;
    assert_eq!(rows.len(), 700);
    assert_eq!(rows[0].target.session_path, Some("/opaque/log.1.jsonl".into()));
    assert_eq!(rows[1].label, "final label");
    assert_eq!(rows[1].tokens, Some(70));
    assert!(reader.contains(&target));
    assert_eq!(reader.revision(), 2);
}

#[test]
fn progressive_refresh_keeps_unseen_rows_until_done_and_retires_real_replacements() {
    let (mut reader, tickets) = start();
    send(&mut reader, &tickets, 19, 0);
    assert!(reader.observe(&reply(7, 19, 19, 0, None,
        vec![project("/p"), tree("/p", "/p"), row("/p", 1), row("/p", 2)])));
    let target = reader.snapshot().unwrap().projects[0].branches[0].sessions[0].target.clone();
    reader.refresh();
    send(&mut reader, &tickets, 20, 0);
    assert!(reader.observe(&reply(7, 20, 20, 0, Some(2), vec![project("/p"), tree("/p", "/p")])));
    assert!(reader.contains(&target));
    assert!(!reader.disproves(&target, 19));
    send(&mut reader, &tickets, 20, 2);
    let mut replacement = row("/p", 1);
    replacement["id"] = json!("new-id");
    assert!(reader.observe(&reply(7, tickets.get(), 20, 2, Some(3), vec![replacement])));
    assert!(!reader.contains(&target));
    assert!(reader.disproves(&target, 19));
    send(&mut reader, &tickets, 20, 3);
    assert!(reader.observe(&reply(7, tickets.get(), 20, 3, None, vec![])));
    assert!(reader.disproves(&target, 19));
    assert_eq!(reader.snapshot().unwrap().projects[0].branches[0].sessions.len(), 1);
}

#[test]
fn worktree_owner_handoff_survives_fallback_recovery_and_session_changes() {
    let (mut reader, tickets) = start();
    send(&mut reader, &tickets, 19, 0);
    assert!(reader.observe(&reply(7, 19, 19, 0, None, vec![
        project("/main"), tree("/main", "/main"), tree("/main", "/linked"),
        row("/linked", 1), row("/linked", 2), tree("/main", "/sibling"), row("/sibling", 3),
    ])));
    let target = reader.snapshot().unwrap().projects[0].branches[1].sessions[0].target.clone();
    let sibling = reader.snapshot().unwrap().projects[0].branches[2].sessions[0].target.clone();
    reader.take_diff();
    reader.refresh();
    send(&mut reader, &tickets, 20, 0);
    assert!(reader.observe(&reply(7, 20, 20, 0, Some(5), vec![
        project("/main"), tree("/main", "/main"), project("/linked"), tree("/linked", "/linked"),
        json!({"kind":"unavailable","cwd":"/linked"}),
    ])));
    assert_eq!(reader.notice(), None);
    let snapshot = reader.snapshot().unwrap();
    assert_eq!(snapshot.projects[0].branches.iter().map(|b| b.cwd.as_str()).collect::<Vec<_>>(), ["/main", "/sibling"]);
    assert_eq!(snapshot.projects[1].branches[0].sessions.len(), 2);
    assert!(reader.contains(&target) && !reader.disproves(&target, 19));
    assert!(reader.contains(&sibling));
    assert!(reader.take_diff().reconcile);
    send(&mut reader, &tickets, 20, 5);
    assert!(reader.observe(&reply(7, tickets.get(), 20, 5, None, vec![
        tree("/main", "/sibling"), row("/sibling", 3),
    ])));
    assert_eq!(reader.notice(), Some(PARTIAL));
    assert!(reader.contains(&target) && reader.contains(&sibling));
    reader.take_diff();

    reader.refresh();
    let generation = tickets.get() + 1;
    send(&mut reader, &tickets, generation, 0);
    let mut updated = row("/linked", 1);
    updated["label"] = json!("updated after recovery");
    assert!(reader.observe(&reply(7, tickets.get(), generation, 0, Some(5), vec![
        project("/main"), tree("/main", "/main"), tree("/main", "/linked"), updated, row("/linked", 4),
    ])));
    assert_eq!(reader.notice(), None);
    assert!(reader.contains(&target) && !reader.disproves(&target, 19));
    assert_eq!(reader.snapshot().unwrap().projects[0].branches[2].sessions[0].label, "updated after recovery");
    assert!(reader.take_diff().reconcile);
    send(&mut reader, &tickets, generation, 5);
    assert!(reader.observe(&reply(7, tickets.get(), generation, 5, None, vec![
        tree("/main", "/sibling"), row("/sibling", 3),
    ])));
    assert_eq!(reader.notice(), None);
    assert_eq!(reader.snapshot().unwrap().projects.len(), 1);
    assert!(reader.contains(&target) && reader.contains(&sibling));
    assert!(!reader.contains(&ConversationTarget { session_path: Some("/opaque/log.2.jsonl".into()), ..target.clone() }));
    assert!(reader.disproves(&ConversationTarget { session_path: Some("/opaque/log.2.jsonl".into()), ..target.clone() }, 19));
    reader.take_diff();

    // The next unchanged generation uses the ordinary incremental journal.
    reader.refresh();
    let generation = tickets.get() + 1;
    send(&mut reader, &tickets, generation, 0);
    let mut updated = row("/linked", 1);
    updated["label"] = json!("updated after recovery");
    assert!(reader.observe(&reply(7, tickets.get(), generation, 0, Some(7), vec![
        project("/main"), tree("/main", "/main"), tree("/main", "/linked"), updated, row("/linked", 4),
        tree("/main", "/sibling"), row("/sibling", 3),
    ])));
    let diff = reader.take_diff();
    assert!(diff.projects.is_empty() && diff.branches.is_empty() && diff.added_cwds.is_empty() && !diff.reconcile);
    send(&mut reader, &tickets, generation, 7);
    assert!(reader.observe(&reply(7, tickets.get(), generation, 7, None, vec![])));
    assert_eq!(reader.notice(), None);
    assert!(reader.contains(&target));
}

#[test]
fn paths_are_opaque_absolute_strings_without_a_second_canonicalizer() {
    let path = format!("/opaque/../{}//log.jsonl", "x".repeat(5000));
    assert_eq!(absolute_path(&json!(path)), Some(path.as_str()));
    assert_eq!(absolute_path(&json!("relative")), None);
}

#[test]
fn only_a_complete_changed_identity_disproves_the_admitted_row() {
    let (mut reader, tickets) = start();
    let original = || vec![project("/p"), tree("/p", "/p"), row("/p", 4)];
    let publish = |reader: &mut CatalogReader, items| {
        reader.refresh();
        let generation = tickets.get() + 1;
        send(reader, &tickets, generation, 0);
        assert!(reader.observe(&reply(7, generation, generation, 0, None, items)));
    };
    publish(&mut reader, original());
    let target = reader.snapshot().unwrap().projects[0].branches[0].sessions[0].target.clone();
    let mut renamed = original();
    renamed[2]["label"] = json!("new label");
    publish(&mut reader, renamed);
    assert!(reader.contains(&target) && !reader.disproves(&target, 19));
    publish(&mut reader, vec![project("/p"), tree("/p", "/p"), json!({"kind":"unavailable","cwd":"/p"})]);
    assert!(!reader.disproves(&target, 19));
    let mut replacement = original();
    replacement[2]["id"] = json!("replacement");
    publish(&mut reader, replacement);
    assert!(reader.disproves(&target, 19));
}
