use super::*;

#[test]
fn oneiron_recent_rows_keep_exact_routes_and_actual_time_order() {
    let mut tree = Tree::demo();
    tree.set_backend_sessions("/work", ["unknown", "old", "new", "tied"].into_iter()
        .map(|route| (route.to_owned(), "Same title".to_owned())).collect());
    tree.set_session_facts("/work", [
        ("old".into(), None, Some(1.), None),
        ("new".into(), None, Some(2.), None),
        ("tied".into(), None, Some(2.), None),
    ]);
    tree.sort = SessionSort::Oldest;
    tree.merge_backend_local_drafts(&["local-draft:temporary".to_owned()]);
    let recent = tree.recent();
    let routes: Vec<_> = recent.iter().map(|row| match &row.key {
        SessionKey::Backend { project, route } if project.as_ref() == "/work" => route.as_ref(),
        _ => panic!("recent must contain only registered sessions from the current catalog"),
    }).collect();
    assert_eq!(routes, ["new", "tied", "old"]);
    assert!(tree.selected().is_none());
}

#[test]
fn projected_session_shares_long_catalog_title() {
    let mut tree = Tree::demo();
    // Exercise the heap-backed case, not SharedString's small inline representation.
    tree.set_backend_sessions("/work", vec![("route".into(), "项目讨论".repeat(24))]);
    let sessions = tree.sessions();
    let rows = tree.rows();
    let [_, Row::Session { name, .. }] = rows.as_slice() else { panic!("expected project and session"); };
    assert_eq!(name.as_ptr(), sessions[0].name.as_ptr());
}

#[test]
fn shift_selection_tracks_exact_keys_across_refresh_and_host_adoption() {
    let mut tree = Tree::demo();
    let rows = |names: &[&str]| names.iter().map(|name| (name.to_string(), "Same title".into())).collect();
    tree.set_backend_sessions("/work", rows(&["a", "b", "c"]));
    let keys: Vec<_> = tree.sessions().iter().map(|s| s.key.clone()).collect();
    tree.select_backend_route(Some("a"));
    tree.select_row(keys[2].clone(), true);
    assert!(!tree.is_selected(&keys[1]));
    tree.select_backend_route(Some("a"));
    tree.set_backend_sessions("/work", rows(&["c", "b", "a"]));
    tree.select_backend_route(Some("c"));
    assert_eq!(tree.selected(), Some(&keys[2]));
    assert!(tree.is_selected(&keys[0]));
    tree.set_backend_sessions("/work", rows(&["c", "b", "replacement"]));
    assert!(!tree.is_selected(&keys[0]));
    assert_eq!(tree.sessions().iter().filter(|s| tree.is_selected(&s.key)).count(), 1);
}

#[test]
fn backend_list_modes_keep_unknown_distinct_and_preserve_selection() {
    let mut tree = Tree::demo();
    tree.set_backend_sessions("/work", ["Unknown", "Idle", "Running"].into_iter()
        .map(|name| (name.to_owned(), name.to_owned())).collect());
    tree.select_backend_route(Some("Unknown"));
    tree.set_session_facts("/work", [
        ("Idle".into(), Some(false), Some(1.), Some(0)),
        ("Running".into(), Some(true), Some(2.), Some(32)),
        ("Unknown".into(), None, Some(f64::NAN), Some(u64::MAX)),
    ]);
    let names = |tree: &Tree, query: &str| tree.row_plan(query, 1.).rows().iter().filter_map(|row| match &row.row {
        Row::Session { name, .. } => Some(name.to_string()), _ => None,
    }).collect::<Vec<_>>();
    for (sort, expected) in [
        (SessionSort::Recent, ["Running", "Idle", "Unknown"]),
        (SessionSort::Oldest, ["Idle", "Running", "Unknown"]),
        (SessionSort::RunningFirst, ["Running", "Idle", "Unknown"]),
        (SessionSort::MostTokens, ["Running", "Idle", "Unknown"]),
        (SessionSort::FewestTokens, ["Idle", "Running", "Unknown"]),
        (SessionSort::Manual, ["Unknown", "Idle", "Running"]),
    ] {
        tree.set_sort(sort);
        assert_eq!(names(&tree, ""), expected.map(str::to_owned).to_vec());
    }
    tree.set_filter(SessionFilter::Idle);
    assert_eq!(names(&tree, ""), vec!["Idle".to_owned()]);
    assert!(names(&tree, "running").is_empty());
    tree.set_filter(SessionFilter::Running);
    assert_eq!(names(&tree, "running"), vec!["Running".to_owned()]);
    assert!(tree.set_session_facts("/work", [("Running".into(), None, None, None)]));
    assert!(names(&tree, "running").is_empty());
    assert!(matches!(tree.selected(), Some(SessionKey::Backend { route, .. }) if route.as_ref() == "Unknown"));
    assert_eq!(tree.sessions().len(), 3);
}

#[test]
fn backend_archive_hides_routes_without_retiring_selection_or_discovery() {
    let mut tree = Tree::demo();
    let draft = "local-draft:12345678-1234-4abc-8def-1234567890ab";
    tree.set_backend_sessions("/work", vec![("opaque-route".into(), "Saved".into()), ("other".into(), "Other".into())]);
    tree.merge_backend_local_drafts(&[draft.to_owned()]);
    tree.select_backend_route(Some("opaque-route"));
    let active = tree.selected().unwrap().clone();
    let draft_key = tree.sessions()[2].key.clone();
    let project = |epoch, cwd: &str, revision, archived| SidebarOrganizerProjection {
        epoch, cwd: cwd.into(), revision, layout: Default::default(),
        archived_paths: if archived { ["/saved".into(), "/allocated".into()].into() } else { Default::default() },
    };
    tree.set_organizer_owner(7, "/work", true);
    tree.bind_fixture_session("opaque-route", "/saved");
    tree.bind_fixture_session(draft, "/allocated");
    assert!(!tree.project_organizer(project(6, "/work", 8, true)));
    assert!(!tree.project_organizer(project(7, "/other", 8, true)));
    assert!(tree.project_organizer(project(7, "/work", 8, true)));
    assert!(tree.is_archived(&active) && tree.is_archived(&draft_key));
    assert!(tree.backend_path_archived("/work", "/saved"));
    assert!(!tree.backend_path_archived("/other", "/saved"));
    assert_eq!(tree.archive_count(), Some(2));
    assert_eq!(tree.sessions().len(), 3);
    assert_eq!(tree.selected(), Some(&active));
    assert_eq!(tree.rows().len(), 2);
    assert!(!tree.project_organizer(project(7, "/work", 7, false)));
    assert!(tree.project_organizer(project(7, "/work", 9, false)));
    assert_eq!(tree.rows().len(), 4);
    assert_eq!(tree.selected(), Some(&active));
    assert!(tree.set_organizer_owner(8, "/work", true));
    assert_eq!(tree.archive_count(), None);
    assert!(!tree.project_organizer(project(7, "/work", 10, true)));
}

#[test]
fn backend_folder_ranks_and_search_use_the_same_rows() {
    use super::super::organizer::{OrganizerFolder, OrganizerLayout, OrganizerPlacement};
    let mut tree = Tree::demo();
    tree.set_backend_sessions("/work", vec![("session:/a\0a".into(), "Alpha".into()), ("session:/b\0b".into(), "Beta".into())]);
    tree.set_organizer_owner(1, "/work", true);
    let mut projection = SidebarOrganizerProjection { epoch: 1, cwd: "/work".into(), revision: 4,
        archived_paths: Default::default(), layout: OrganizerLayout {
            folders: vec![OrganizerFolder { id: "f".into(), name: "Folder".into(), parent: None, collapsed: true, order: Some(0) }],
            placements: [("/a".into(), OrganizerPlacement { folder: Some("f".into()), order: None })].into(),
        },
    };
    assert!(tree.project_organizer(projection.clone()));
    assert!(matches!(tree.rows().as_slice(), [_, Row::Group { expanded: false, .. }, Row::Session { name, .. }] if &**name == "Beta"));
    let search = tree.row_plan("alpha", 1.);
    assert!(matches!(&search.rows()[2].row, Row::Session { name, depth: 2, .. } if &**name == "Alpha"));
    assert_eq!(search.rows()[1].end, 3);
    assert_eq!(tree.rows().len(), 3);
    projection.revision += 1;
    projection.layout.folders[0].order = Some(2);
    projection.layout.placements.insert("/b".into(), OrganizerPlacement { folder: None, order: Some(1) });
    assert!(tree.project_organizer(projection.clone()));
    assert!(matches!(tree.rows().as_slice(), [_, Row::Session { name, .. }, Row::Group { expanded: false, .. }] if &**name == "Beta"));
    assert!(tree.row_plan("alpha", 1.).rows().len() == 3);
    projection.revision += 1;
    projection.archived_paths.insert("/a".into());
    assert!(tree.project_organizer(projection));
    assert!(tree.row_plan("alpha", 1.).rows().is_empty());
}

#[test]
fn allocated_draft_keeps_its_card_and_selection_when_the_title_arrives() {
    let mut tree = Tree::demo();
    let route = "local-draft:12345678-1234-4abc-8def-1234567890ab";
    tree.set_backend_sessions("/work", vec![]);
    tree.merge_backend_local_drafts(&[route.into()]);
    assert!(tree.select_backend_route(Some(route)));
    let selected = tree.selected().unwrap().clone();
    for name in ["首条消息", "自动标题", "手动改名"] {
        tree.set_backend_sessions("/work", vec![(route.into(), name.into())]);
        assert_eq!(tree.sessions().len(), 1);
        assert_eq!(tree.selected(), Some(&selected));
        assert_eq!(tree.session(&selected).unwrap().name.as_ref(), name);
    }
    tree.set_backend_sessions("/other", vec![]);
    tree.set_backend_sessions("/work", vec![(route.into(), "手动改名".into())]);
    assert_eq!(tree.session(&selected).unwrap().name.as_ref(), "手动改名");
}

#[test]
fn recovered_drafts_append_only_and_preserve_selection_and_fold() {
    let first = "local-draft:12345678-1234-4abc-8def-1234567890ab";
    let second = "local-draft:12345678-1234-4abc-9def-1234567890ab";
    let mut tree = Tree::demo();
    tree.set_backend_sessions("workspace", vec![]);
    let key = tree.local_draft(first).unwrap();
    tree.select(key.clone());
    tree.toggle(NodeKey::BackendProject(Rc::from("workspace")));

    tree.merge_backend_local_drafts(&[
        second.into(), "local-draft:1".into(), first.into(), second.into(),
        "local-draft:12345678-1234-1abc-9def-1234567890ab".into(),
        "/private/journal.json".into(),
    ]);

    let rows = tree.sessions();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].key, key);
    assert_eq!(&*rows[0].name, "新会话 1");
    assert_eq!(&*rows[1].name, "新会话 2");
    assert_eq!(tree.selected(), Some(&key));
    assert!(matches!(tree.rows().as_slice(), [Row::Group { expanded: false, .. }]));
    assert!(tree.select_backend_route(Some(second)));

    let removed = std::collections::BTreeSet::from([first.to_owned()]);
    assert!(!tree.remove_backend_local_drafts("other", &removed));
    assert!(tree.remove_backend_local_drafts("workspace", &removed));
    assert!(tree.session_row_identity(&key).is_none());
    assert!(!tree.select_backend_route(Some(first)));
    let selected = tree.selected().unwrap();
    assert_eq!(tree.session_row_identity(selected), Some(("workspace", second)));
    assert_eq!(&*tree.sessions()[0].name, "新会话 2");
    assert!(matches!(tree.rows().as_slice(), [Row::Group { expanded: false, .. }]));
}

#[test]
fn project_folds_without_resetting_worktree_expansion() {
    let mut tree = Tree::demo();
    let project = NodeKey::Project("/demo/pion");
    assert!(matches!(tree.rows().as_slice(), [
        Row::Group { key: NodeKey::Project("/demo/pion"), name: Cow::Borrowed("旅行手账"), depth: 0, expanded: true },
        Row::Group { key: NodeKey::Branch("/demo/pion"), name: Cow::Borrowed("main"), depth: 1, expanded: true },
        Row::Group { key: NodeKey::Folder { cwd: "/demo/pion", id: "design" }, depth: 2, .. },
        Row::Session { key: SessionKey::Local { cwd: "/demo/pion", path }, depth: 2, .. },
        Row::Group { key: NodeKey::Branch("/demo/pion-feature"), name: Cow::Borrowed("feature/sidebar"), depth: 1, expanded: false },
    ] if path.as_ref() == "/demo/sessions/welcome"));

    tree.toggle(NodeKey::Branch("/demo/pion"));
    tree.toggle(NodeKey::Branch("/demo/pion-feature"));
    tree.toggle(project.clone());
    assert!(matches!(tree.rows().as_slice(), [Row::Group { key, expanded: false, .. }] if key == &project));
    tree.toggle(project);
    assert!(matches!(tree.rows().as_slice(), [
        Row::Group { key: NodeKey::Project("/demo/pion"), expanded: true, .. },
        Row::Group { key: NodeKey::Branch("/demo/pion"), expanded: false, .. },
        Row::Group { key: NodeKey::Branch("/demo/pion-feature"), expanded: true, .. },
        Row::Session { key: SessionKey::Local { cwd: "/demo/pion-feature", path }, depth: 2, .. },
    ] if path.as_ref() == "/demo/sessions/sidebar"));
}

#[test]
fn nesting_and_selection_survive_independent_collapses() {
    let mut tree = Tree::demo();
    let design = NodeKey::Folder { cwd: "/demo/pion", id: "design" };
    let motion = NodeKey::Folder { cwd: "/demo/pion", id: "motion" };
    tree.toggle(design.clone()); tree.toggle(motion.clone());
    let key = SessionKey::Local { cwd: "/demo/pion", path: "/demo/sessions/motion".into() };
    tree.select(key.clone());
    assert_eq!(tree.selected(), Some(&key));
    assert!(tree.rows().iter().any(|r| matches!(r, Row::Session { key: k, depth: 4, .. } if k == &key)));
    tree.toggle(design.clone());
    assert!(!tree.rows().iter().any(|r| matches!(r, Row::Session { key: k, .. } if k == &key)));
    tree.toggle(design);
    assert_eq!(tree.selected(), Some(&key));
    assert!(tree.rows().iter().any(|r| matches!(r, Row::Session { key: k, .. } if k == &key)));
}

#[test]
fn search_reveals_matching_ancestors_without_changing_folds() {
    let mut tree = Tree::demo();
    let has_motion = |rows: Vec<DisplayRow>| rows.iter().any(|r| matches!(&r.row,
        Row::Session { name, depth: 4, .. } if &**name == "侧栏动效"));
    assert!(!has_motion(tree.project_rows("")));
    assert!(has_motion(tree.project_rows("侧栏动效")));
    assert!(!has_motion(tree.project_rows("")));
    let key = tree.sessions().into_iter().find(|s| &*s.name == "侧栏动效").unwrap().key.clone();
    tree.toggle_favorite(&key);
    tree.set_archived(&key, true);
    assert_eq!(tree.archived.len(), 1);
    assert!(tree.is_favorite(&key));
    assert!(!has_motion(tree.project_rows("侧栏动效")));
    tree.set_archived(&key, false);
    assert_eq!(tree.archived.len(), 0);
    assert!(has_motion(tree.project_rows("侧栏动效")));
}

#[test]
fn unknown_selection_does_not_replace_existing_selection() {
    let mut tree = Tree::demo();
    let good = SessionKey::Local { cwd: "/demo/pion", path: "/demo/sessions/welcome".into() };
    tree.select(good.clone());
    tree.select(SessionKey::Local { cwd: "/demo/pion", path: "/unknown".into() });
    tree.select(SessionKey::Local { cwd: "/demo/pion-feature", path: "/demo/sessions/welcome".into() });
    assert_eq!(tree.selected(), Some(&good));
    assert!(tree.rows().iter().any(|r| matches!(r, Row::Session { key, .. } if key == &good)));
}
