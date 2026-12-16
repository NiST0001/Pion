use super::*;
use super::super::{SessionFilter, SessionSort};
use crate::{project_catalog::{CatalogProject, CatalogSession}, sidebar::organizer::{OrganizerFolder, OrganizerLayout, OrganizerPlacement}};

const MAIN: &str = "/fixture/project-1";
const LINKED: &str = "/fixture/linked";
const START: &str = "/fixture/project-0";
const OUTSIDE: &str = "/fixture/unregistered";
const DRAFT: &str = "local-draft:12345678-1234-4abc-8def-1234567890ab";

fn branch(cwd: &str, name: &str, count: usize) -> CatalogBranch {
    CatalogBranch { cwd: cwd.into(), name: name.into(), git_branch: true, unavailable: false,
        sessions: (0..count).map(|i| CatalogSession {
            route: format!("session:{cwd}/saved/{i}.jsonl\0sdk-{i}"), registered: false,
            target: ConversationTarget { cwd: cwd.into(), session_path: Some(format!("{cwd}/saved/{i}.jsonl")),
                session_id: Some(format!("sdk-{i}")) },
            label: if i == 0 { "Shared title".into() } else { format!("Saved {i}") },
            mtime: Some(i as f64), tokens: Some(i as u64),
        }).collect() }
}

fn fixture() -> (ProjectCatalog, BTreeMap<String, SidebarOrganizerProjection>) {
    let roots = (0..12).map(|i| {
        let cwd = format!("/fixture/project-{i}");
        let mut branches = vec![branch(&cwd, "main", if i == 1 { 12 } else { 0 })];
        if i == 1 { branches.push(branch(LINKED, "feature", 7)); }
        CatalogProject { cwd, name: format!("Project {i}"), branches, topology_unavailable: false }
    }).collect();
    let organizations = [MAIN, LINKED].into_iter().map(|cwd| {
        let folder = OrganizerFolder { id: "same-id".into(), name: "Folder".into(), parent: None, collapsed: false, order: Some(0) };
        let placements = [(format!("{cwd}/saved/0.jsonl"), OrganizerPlacement { folder: Some(folder.id.clone()), order: None })].into();
        (cwd.into(), SidebarOrganizerProjection { epoch: 1, cwd: cwd.into(), revision: 1,
            archived_paths: Default::default(), layout: OrganizerLayout { folders: vec![folder], placements } })
    }).collect();
    (ProjectCatalog { standalone: Default::default(), projects: roots }, organizations)
}

fn count(tree: &Tree, query: &str, matches: impl Fn(&Row) -> bool) -> usize {
    tree.row_plan(query, 1.).rows().iter().filter(|r| r.in_target && matches(&r.row)).count()
}

fn session_count(tree: &Tree) -> usize {
    count(tree, "", |row| matches!(row, Row::Session { .. }))
}

fn row_key(tree: &Tree, query: &str, cwd: &str) -> SessionKey {
    tree.row_plan(query, 1.).rows().iter().find_map(|row| match &row.row {
        Row::Session { key: key @ SessionKey::Backend { project, .. }, .. } if project.as_ref() == cwd => Some(key.clone()),
        _ => None,
    }).unwrap()
}

#[test]
fn project_menu_uses_the_clicked_root_and_exact_git_branch() {
    use crate::sidebar::ProjectAction::*;
    let (mut catalog, organizations) = fixture();
    let mut tree = Tree::demo();
    tree.set_backend_scope(START);
    tree.set_backend_interactive(true);
    tree.set_project_catalog(&catalog, &organizations);
    let targets = |tree: &Tree| tree.rows().iter().filter_map(|row| tree.project_target(row))
        .filter(|t| t.project_cwd == MAIN).collect::<Vec<_>>();
    let actions = targets(&tree);
    assert_eq!(actions.len(), 3);
    assert_eq!(actions[0].actions(), &[RenameProject, Remove, DeleteProject]);
    assert_eq!(actions[1].actions(), &[RenameBranch]);
    assert_eq!(actions[2].actions(), &[RenameBranch, DeleteBranch]);
    assert_eq!(actions[0].branch, None);
    assert_eq!(actions[1].branch.as_deref(), Some("main"));
    assert_eq!(actions[2].branch.as_deref(), Some("feature"));
    assert_eq!(actions[0].destination("新项目").as_deref(), Some("/fixture/新项目"));
    assert_eq!(actions[1].destination("主线").as_deref(), Some("/fixture/主线"));
    assert_eq!(actions[2].cwd, LINKED);
    assert_eq!(actions[2].destination("feature/中文").as_deref(), Some("/fixture/feature-中文"));
    assert!(actions[0].destination("feature/中文").is_none());
    assert!(actions[2].destination("../other").is_none());
    catalog.projects[1].branches[1].git_branch = false;
    tree.set_project_catalog(&catalog, &organizations);
    assert_eq!(targets(&tree).len(), 2, "detached HEAD has no branch action");
    tree.set_backend_interactive(false);
    assert!(targets(&tree).is_empty());
}

#[test]
fn thousand_single_source_pages_do_linear_adoption_work() {
    ADOPTION_WORK.with(|work| work.set((0, 0, 0)));
    let mut catalog = ProjectCatalog::default();
    let mut tree = Tree::demo();
    for p in 0..1000 {
        let cwd = format!("/fixture/source-{p}");
        catalog.projects.push(CatalogProject { cwd: cwd.clone(), name: cwd.clone(),
            branches: vec![branch(&cwd, "main", 1)], topology_unavailable: false });
        let diff = CatalogDiff { projects: [p].into(), branches: [((p, 0), [0].into())].into(),
            added_cwds: [cwd].into(), ..Default::default() };
        assert!(tree.apply_project_catalog(&catalog, &Default::default(), Some(&diff)));
    }
    // Counters cover actual branch/row comparison visits and new route Rc allocations.
    assert_eq!(ADOPTION_WORK.with(|work| work.get()), (1000, 1000, 1000));
    let rows = &mut catalog.projects[0].branches[0].sessions;
    rows[0].label = "updated existing row".into();
    rows.push(CatalogSession { route: "session:/fixture/second.jsonl\0second".into(), registered: false, target: ConversationTarget { cwd: rows[0].target.cwd.clone(),
        session_path: Some("/fixture/second.jsonl".into()), session_id: Some("second".into()) },
        label: "new".into(), mtime: Some(2.), tokens: None });
    let diff = CatalogDiff { branches: [((0, 0), [0, 1].into())].into(), ..Default::default() };
    tree.apply_project_catalog(&catalog, &Default::default(), Some(&diff));
    assert_eq!(tree.catalog.as_ref().unwrap().worktrees["/fixture/source-0"].sessions[0].name.as_ref(), "updated existing row");
    assert_eq!(ADOPTION_WORK.with(|work| work.get()), (1001, 1002, 1001));
    catalog.projects[0].branches[0].sessions.reverse();
    catalog.projects[1].branches[0].sessions.clear();
    tree.apply_project_catalog(&catalog, &Default::default(), Some(&CatalogDiff { reconcile: true, ..Default::default() }));
    let worktree = &tree.catalog.as_ref().unwrap().worktrees["/fixture/source-0"];
    assert_eq!(worktree.sessions[0].name.as_ref(), "new");
    for (index, row) in worktree.sessions.iter().enumerate() {
        let SessionKey::Backend { route, .. } = &row.key else { unreachable!() };
        assert_eq!(worktree.entries[route].index, index);
        assert!(tree.catalog_target(&row.key).is_some());
    }
    assert!(tree.catalog.as_ref().unwrap().worktrees["/fixture/source-1"].entries.is_empty());
    assert_eq!(ADOPTION_WORK.with(|work| work.get()), (2001, 2002, 1001));
}

#[test]
fn incremental_pages_retain_existing_keys_roots_and_branch_storage() {
    ADOPTION_WORK.with(|work| work.set((0, 0, 0)));
    let mut catalog = ProjectCatalog { standalone: Default::default(), projects: vec![CatalogProject { cwd: MAIN.into(), name: "Project".into(),
        branches: vec![branch(MAIN, "main", 1), branch(LINKED, "feature", 2)], topology_unavailable: false }] };
    let mut tree = Tree::demo();
    tree.set_project_catalog(&catalog, &Default::default());
    let catalog_tree = tree.catalog.as_ref().unwrap();
    let root = catalog_tree.roots[0].cwd.clone();
    let first = catalog_tree.worktrees[MAIN].sessions[0].clone();
    let linked_storage = catalog_tree.worktrees[LINKED].sessions.as_ptr();
    let linked_key = catalog_tree.worktrees[LINKED].sessions[0].key.clone();
    tree.select(first.key.clone());
    for count in 2..=1000 {
        let index = count - 1;
        catalog.projects[0].branches[0].sessions.push(CatalogSession {
            route: format!("session:{MAIN}/saved/{index}.jsonl\0sdk-{index}"), registered: false,
            target: ConversationTarget { cwd: MAIN.into(), session_path: Some(format!("{MAIN}/saved/{index}.jsonl")), session_id: Some(format!("sdk-{index}")) },
            label: format!("Saved {index}"), mtime: Some(index as f64), tokens: Some(index as u64),
        });
        let diff = CatalogDiff { branches: [((0, 0), [index].into())].into(), ..Default::default() };
        assert!(tree.apply_project_catalog(&catalog, &Default::default(), Some(&diff)));
        let current = tree.catalog.as_ref().unwrap();
        assert!(Rc::ptr_eq(&root, &current.roots[0].cwd));
        assert_eq!(linked_storage, current.worktrees[LINKED].sessions.as_ptr());
        let SessionKey::Backend { route: old, .. } = &first.key else { unreachable!() };
        let SessionKey::Backend { route: new, .. } = &current.worktrees[MAIN].sessions[0].key else { unreachable!() };
        assert!(Rc::ptr_eq(old, new));
        assert_eq!(current.worktrees[LINKED].sessions[0].key, linked_key);
        assert_eq!(tree.selected(), Some(&first.key));
    }
    assert_eq!(ADOPTION_WORK.with(|work| work.get()), (1001, 1002, 1002));
    assert!(!tree.set_project_catalog(&catalog, &Default::default()));
    // Terminal sorting and deletion update positions without replacing route storage.
    catalog.projects[0].branches[0].sessions.reverse();
    tree.set_project_catalog(&catalog, &Default::default());
    let current = tree.catalog.as_ref().unwrap();
    assert_eq!(current.worktrees[MAIN].sessions[999].key, first.key);
    assert_eq!(tree.catalog_target(&first.key).unwrap().session_id.as_deref(), Some("sdk-0"));
    catalog.projects[0].branches[0].sessions.pop();
    tree.set_project_catalog(&catalog, &Default::default());
    assert!(tree.catalog_target(&first.key).is_none());
}

#[test]
fn same_path_new_sdk_identity_retires_only_the_old_catalog_key() {
    let (mut catalog, organizations) = fixture();
    let mut tree = Tree::demo();
    tree.set_project_catalog(&catalog, &organizations);
    let key = row_key(&tree, "saved 5", LINKED);
    tree.select(key.clone());
    let replaced = &mut catalog.projects[1].branches[1].sessions[5];
    replaced.target.session_id = Some("replacement".into());
    replaced.route = crate::backend_chat::session_route(replaced.target.session_path.as_deref().unwrap(), "replacement");
    assert!(tree.set_project_catalog(&catalog, &organizations));
    assert!(tree.catalog_target(&key).is_none());
    assert!(tree.selected().is_none());
    assert_eq!(tree.catalog.as_ref().unwrap().worktrees[LINKED].sessions.len(), 7);
}

#[test]
fn folder_drop_uses_one_worktree_and_accepts_a_single_child_returning_to_root() {
    use crate::sidebar::tree::Siblings;
    let (catalog, organizations) = fixture();
    let mut tree = Tree::demo();
    tree.set_backend_scope(START);
    tree.set_project_catalog(&catalog, &organizations);
    let rows = tree.rows();
    let group = |key: NodeKey| rows.iter().find(|r| matches!(r, Row::Group { key: k, .. } if k == &key)).unwrap();
    let folder = |cwd: &str| group(NodeKey::BackendFolder { cwd: Rc::from(cwd), id: Rc::from("same-id") });
    let branch = |cwd: &str| group(NodeKey::BackendBranch(Rc::from(cwd)));
    let capture = |index| {
        let path = format!("{MAIN}/saved/{index}.jsonl");
        let row = rows.iter().find(|r| matches!(r, Row::Session { key, .. } if tree.display_path(key) == Some(&path))).unwrap();
        Siblings::capture(&tree, &tree.row_plan("", 1.), row).unwrap()
    };
    let child = capture(0);
    assert!(child.folder_destination(folder(MAIN)).is_none());
    assert!(child.folder_destination(branch(LINKED)).is_none());
    assert_eq!(child.folder_destination(branch(MAIN)).unwrap().id, None);
    let root = capture(1);
    assert!(root.folder_destination(branch(MAIN)).is_none());
    assert!(root.folder_destination(folder(LINKED)).is_none());
    assert_eq!(root.folder_destination(folder(MAIN)).unwrap().id.as_deref(), Some("same-id"));
    assert!(root.destination(folder(MAIN), false).is_some());
}

#[test]
fn manual_tree_order_follows_saved_roots_and_direct_children_across_refresh() {
    use crate::sidebar::tree::Siblings;
    let (mut catalog, organizations) = fixture();
    let mut tree = Tree::demo();
    tree.set_backend_scope(START);
    tree.set_project_catalog(&catalog, &organizations);
    let group = |tree: &Tree, key: NodeKey| tree.rows().into_iter().find(|row|
        matches!(row, Row::Group { key: actual, .. } if *actual == key)).unwrap();
    let project = |cwd: &str| NodeKey::BackendProject(Rc::from(cwd));
    let branch = |cwd: &str| NodeKey::BackendBranch(Rc::from(cwd));
    for (source, target) in [(project(MAIN), project(START)), (branch(LINKED), branch(MAIN))] {
        let siblings = Siblings::capture(&tree, &tree.row_plan("", 1.), &group(&tree, source)).unwrap();
        assert!(siblings.destination(&group(&tree, branch(START)), true).is_none());
        let to = siblings.destination(&group(&tree, target), false).unwrap();
        assert!(matches!(tree.reorder(siblings, to), Some(crate::sidebar::tree::Reorder::Layout)));
    }
    let mut saved = serde_json::json!(tree.layout);
    saved["closed_projects"] = serde_json::json!([START]);
    saved["closed_branches"] = serde_json::json!([LINKED]);
    let mut tree = Tree::demo();
    tree.restore_layout(serde_json::from_value(saved).unwrap());
    tree.set_backend_scope(START);
    tree.set_project_catalog(&catalog, &organizations);
    let rows = tree.rows();
    assert!(rows[0].same_target(&group(&tree, project(MAIN))));
    assert!(rows[1].same_target(&group(&tree, branch(LINKED))));
    assert!(rows[2].same_target(&group(&tree, branch(MAIN))));
    assert!(matches!(group(&tree, project(START)), Row::Group { expanded:false, .. }));
    let captured = Siblings::capture(&tree, &tree.row_plan("", 1.), &rows[3]).unwrap();
    assert_eq!(captured.destination(&rows[4], true), None, "nested session");
    let replaced = &mut catalog.projects[1].branches[0].sessions[2];
    replaced.target.session_id = Some("replacement".into());
    replaced.route = crate::backend_chat::session_route(replaced.target.session_path.as_deref().unwrap(), "replacement");
    tree.set_project_catalog(&catalog, &organizations);
    assert!(!captured.current(&tree, &tree.row_plan("", 1.)));
    assert_eq!(session_count(&tree), 12);
}

#[test]
fn all_registered_projects_and_exact_worktrees_render_from_a_non_target_start() {
    let (catalog, mut organizations) = fixture();
    let mut tree = Tree::demo();
    tree.set_backend_scope(START);
    tree.set_project_catalog(&catalog, &organizations);
    assert_eq!(count(&tree, "", |r| matches!(r, Row::Group { key: NodeKey::BackendProject(_), .. })), 12);
    assert_eq!(count(&tree, "", |r| matches!(r, Row::Group { key: NodeKey::BackendBranch(_), depth: 1, expanded: true, .. })), 13);
    assert_eq!(count(&tree, "", |r| matches!(r, Row::Group { key: NodeKey::BackendFolder { .. }, depth: 2, .. })), 2);
    assert_eq!(session_count(&tree), 19);
    assert!(Rc::ptr_eq(&tree.row_plan("", 1.), &tree.row_plan("", 1.)));
    let a = row_key(&tree, "shared title", MAIN);
    let b = row_key(&tree, "shared title", LINKED);
    for (key, cwd) in [(&a, MAIN), (&b, LINKED)] {
        tree.select(key.clone());
        let (target, label) = tree.selected_catalog_target("").unwrap();
        assert_eq!(target.cwd, cwd);
        assert_eq!(target.session_path, Some(format!("{cwd}/saved/0.jsonl")));
        assert_eq!(target.session_id.as_deref(), Some("sdk-0"));
        assert_eq!(label, "Shared title");
        assert!(!crate::sidebar::active_chat_route(&tree, key) && tree.backend_project() != Some(cwd));
    }
    tree.set_filter(SessionFilter::Idle);
    assert_eq!(session_count(&tree), 0);
    assert_eq!(tree.selected_catalog_target(""), None);
    tree.set_filter(SessionFilter::All);
    tree.set_sort(SessionSort::MostTokens);
    assert!(matches!(tree.row_plan("", 1.).rows().iter().filter_map(|r| match &r.row {
        Row::Session { key: SessionKey::Backend { project, .. }, name, depth: 2, .. }
            if project.as_ref() == LINKED => Some(name.as_ref()),
        _ => None,
    }).next(), Some("Saved 6")));
    tree.set_sort(SessionSort::Manual);

    let linked_folder = NodeKey::BackendFolder { cwd: Rc::from(LINKED), id: Rc::from("same-id") };
    tree.toggle(linked_folder.clone());
    assert_eq!(session_count(&tree), 18);
    assert_eq!(tree.selected_catalog_target(""), None);
    assert_eq!(count(&tree, "shared title", |r| matches!(r, Row::Session { .. })), 2);
    assert_eq!(tree.selected_catalog_target("shared title").unwrap().0.cwd, LINKED);
    let project = NodeKey::BackendProject(Rc::from(MAIN));
    tree.toggle(project.clone());
    tree.set_backend_scope(LINKED);
    organizations.get_mut(MAIN).unwrap().revision += 1;
    organizations.get_mut(MAIN).unwrap().archived_paths.insert(format!("{MAIN}/saved/0.jsonl"));
    tree.set_project_catalog(&catalog, &organizations);
    assert_eq!(session_count(&tree), 0);
    tree.toggle(project);
    assert_eq!(session_count(&tree), 17);
    assert!(tree.is_archived(&a));
    assert!(!tree.is_archived(&b));
    tree.toggle(linked_folder);
    assert_eq!(session_count(&tree), 18);
    tree.select(a);
    assert_eq!(tree.selected_catalog_target("shared title"), None);
    assert_eq!(row_key(&tree, "shared title", LINKED), b);
}

#[test]
fn directory_probe_failures_keep_visible_exact_sessions_openable() {
    let (mut catalog, organizations) = fixture();
    let target = catalog.projects[1].branches[1].sessions[0].target.clone();
    let mut tree = Tree::demo();
    tree.set_backend_scope(START);
    for (unavailable, topology_unavailable) in [(true, false), (false, true)] {
        catalog.projects[1].topology_unavailable = topology_unavailable;
        catalog.projects[1].branches[1].unavailable = unavailable;
        assert!(tree.set_project_catalog(&catalog, &organizations));
        let key = row_key(&tree, "shared title", LINKED);
        assert!(tree.session_activation_enabled(&key));
        assert!(!crate::sidebar::active_chat_route(&tree, &key));
        tree.select(key);
        assert_eq!(tree.selected_catalog_target(""), Some((target.clone(), "Shared title".into())));
        let hint = if unavailable { "会话暂不可用" } else { "分支目录暂不可用" };
        assert_eq!(count(&tree, "", |row| matches!(row, Row::Group { name, .. } if name.ends_with(hint))), 1);
    }
}

#[test]
fn new_session_position_survives_first_send_and_catalog_replacement() {
    use crate::project_catalog::CatalogReader;
    use pion_native_dev::p7_display::NewSessionPosition;

    let mut tree = Tree::demo();
    tree.set_backend_scope(MAIN);
    let mut catalog = CatalogReader::default();
    let mut saved = branch(MAIN, "main", 5).sessions;
    let pending = saved.split_off(2);
    catalog.replace_sessions(MAIN, saved.clone());
    let refresh = |tree: &mut Tree, catalog: &CatalogReader| {
        tree.set_project_catalog(catalog.snapshot().unwrap(), &Default::default());
    };
    let keys = |tree: &Tree| tree.rows().into_iter().filter_map(|row| match row {
        Row::Session { key, .. } => Some(key), _ => None,
    }).collect::<Vec<_>>();
    refresh(&mut tree, &catalog);
    let mut expected = keys(&tree);
    let first = tree.new_draft().unwrap();
    let second = tree.new_draft().unwrap();
    expected.insert(0, first.clone());
    expected.insert(0, second.clone());
    assert_eq!(keys(&tree), expected);
    tree.new_session_position = NewSessionPosition::Bottom;
    let last = tree.new_draft().unwrap();
    expected.push(last.clone());
    tree.select(last.clone());
    assert_eq!(keys(&tree), expected);

    // First sends can finish in a different order. The catalog prepends each new file.
    for (key, mut row) in [last.clone(), first, second].into_iter().zip(pending) {
        let SessionKey::Backend { route, .. } = key else { unreachable!() };
        row.route = route.to_string();
        catalog.put_session(row.clone());
        refresh(&mut tree, &catalog);
        assert_eq!(keys(&tree), expected);
        row.label = "自动标题".into();
        row.registered = true;
        saved.insert(0, row);
    }
    catalog.replace_sessions(MAIN, saved);
    refresh(&mut tree, &catalog);
    assert_eq!(keys(&tree), expected);
    assert_eq!(tree.selected(), Some(&last));
    tree.set_backend_scope(START);
    tree.set_backend_scope(MAIN);
    assert_eq!(keys(&tree), expected);
}

#[test]
fn new_session_position_yields_to_explicit_folder_and_sibling_order() {
    let (mut catalog, mut organizations) = fixture();
    let mut tree = Tree::demo();
    tree.set_backend_scope(MAIN);
    tree.set_project_catalog(&catalog, &organizations);
    let key = tree.new_draft().unwrap();
    let SessionKey::Backend { route, .. } = &key else { unreachable!() };
    let rows = &mut catalog.projects[1].branches[0].sessions;
    rows[1].route = route.to_string();
    let path = rows[1].target.session_path.clone().unwrap();
    tree.set_project_catalog(&catalog, &organizations);
    let location = |tree: &Tree| tree.rows().iter().position(|row|
        matches!(row, Row::Session { key: k, .. } if k == &key)).unwrap();
    let folder = tree.rows().iter().position(|row| matches!(row,
        Row::Group { key: NodeKey::BackendFolder { cwd, .. }, .. } if &**cwd == MAIN)).unwrap();
    assert_eq!(location(&tree), folder - 1);
    let layout = organizations.get_mut(MAIN).unwrap();
    layout.revision += 1;
    layout.layout.placements.insert(path, OrganizerPlacement { folder: None, order: Some(1) });
    tree.set_project_catalog(&catalog, &organizations);
    assert_eq!(location(&tree), folder + 1, "after the folder and its child");
}

#[test]
fn switching_projects_keeps_the_saved_slot_and_owner_wide_status_filter() {
    let (mut catalog, organizations) = fixture();
    catalog.projects[1].branches[0].sessions[3].route = DRAFT.into();
    let mut tree = Tree::demo();
    tree.set_project_catalog(&catalog, &organizations);
    let rows = &catalog.projects[1].branches[0].sessions;
    let path = |i: usize| rows[i].target.session_path.clone().unwrap();
    tree.set_backend_scope(MAIN);
    assert!(tree.select_backend_route(Some(DRAFT)));
    tree.set_running_paths(Some(Rc::new([path(3), path(7)].into())));
    let names = |tree: &Tree| tree.rows().into_iter().filter_map(|r| match r {
        Row::Session { name, depth, .. } => Some((name.to_string(), depth)), _ => None,
    }).collect::<Vec<_>>();
    let manual = names(&tree);
    tree.set_filter(SessionFilter::Running);
    let running = names(&tree);
    assert_eq!(running, [("Saved 3".to_owned(), 2), ("Saved 7".to_owned(), 2)]);
    tree.set_filter(SessionFilter::Idle);
    assert_eq!(session_count(&tree), manual.len() - 2, "a bound UUID already has a running status");
    tree.set_filter(SessionFilter::All);
    tree.set_sort(SessionSort::RunningFirst);
    let sorted = names(&tree);
    assert_eq!(&sorted[1..3], running);
    tree.set_filter(SessionFilter::Running);
    tree.set_backend_scope(START);
    assert_eq!(names(&tree), running);
    tree.set_filter(SessionFilter::All);
    assert_eq!(names(&tree), sorted);
    tree.set_sort(SessionSort::Manual);
    tree.set_filter(SessionFilter::Running);
    tree.set_running_paths(Some(Rc::new([path(7)].into())));
    assert_eq!(names(&tree), running[1..]);
    tree.set_filter(SessionFilter::Idle);
    assert_eq!(session_count(&tree), manual.len() - 1);
    tree.set_filter(SessionFilter::All);
    assert_eq!(names(&tree), manual);
    tree.set_sort(SessionSort::RunningFirst);
    assert_eq!(names(&tree)[1].0, "Saved 7");
}

#[test]
fn catalog_open_keeps_the_clicked_rows_original_slot_before_active_list_ack() {
    let (catalog, organizations) = fixture();
    let mut tree = Tree::demo();
    tree.set_backend_scope(START);
    tree.set_project_catalog(&catalog, &organizations);
    let key = row_key(&tree, "saved 5", LINKED);
    let SessionKey::Backend { route, .. } = &key else { panic!("catalog route"); };
    let snapshot = |tree: &Tree| tree.rows().into_iter().filter_map(|row| match row {
        Row::Session { key, depth, .. } => Some((key, depth)),
        _ => None,
    }).collect::<Vec<_>>();
    let before = snapshot(&tree);
    tree.select(key.clone());
    let plan = tree.row_plan("", 1.);
    tree.set_backend_scope(LINKED);
    tree.select_backend_route(Some(route.as_ref()));
    assert_eq!(snapshot(&tree), before);
    assert_eq!(tree.selected(), Some(&key));
    assert!(Rc::ptr_eq(&plan, &tree.row_plan("", 1.)));
    assert!(!tree.set_project_catalog(&catalog, &organizations));
    assert!(Rc::ptr_eq(&plan, &tree.row_plan("", 1.)));
}

#[test]
fn indexed_removal_and_rename_survive_scope_changes_and_drafts_stay_local() {
    let (mut catalog, organizations) = fixture();
    let mut tree = Tree::demo();
    tree.set_project_catalog(&catalog, &organizations);
    tree.set_backend_scope(MAIN);
    tree.merge_backend_local_drafts(&[DRAFT.into()]);
    assert_eq!(session_count(&tree), 20);
    assert!(tree.select_backend_route(Some(DRAFT)));
    assert_eq!(tree.selected_catalog_target(""), None);
    let key = row_key(&tree, "shared title", MAIN);
    let rows = &mut catalog.projects[1].branches[0].sessions;
    rows.truncate(1);
    rows[0].label = "New active title".into();
    tree.set_project_catalog(&catalog, &organizations);
    assert_eq!(session_count(&tree), 9);
    tree.select(key.clone());
    assert_eq!(tree.selected_catalog_target("").unwrap().1, "New active title");
    assert_eq!(tree.recent()[0].name.as_ref(), "New active title");
    tree.set_backend_scope(LINKED);
    assert_eq!(session_count(&tree), 8);
    assert_eq!(count(&tree, "new active", |row| matches!(row, Row::Session {..})), 1);
    tree.set_backend_scope(MAIN);
    tree.select(key);
    catalog.projects[1].branches[0].sessions.clear();
    tree.set_project_catalog(&catalog, &organizations);
    assert_eq!(session_count(&tree), 7);
    assert!(tree.selected().is_none() && tree.recent().is_empty());
    tree.set_backend_sessions(OUTSIDE, vec![("legacy".into(), "Isolated".into())]);
    assert_eq!(count(&tree, "", |r| matches!(r, Row::Group { key: NodeKey::BackendProject(_), .. })), 13);
    assert_eq!(session_count(&tree), 8);
    tree.select_backend_route(Some("legacy"));
    assert_eq!(tree.selected_catalog_target(""), None);
}

// Real CatalogReader admission/refresh/observe, through an isolated G1 peer.
// The peer serves metadata only: no SDK, profile, Git or GUI operations.
#[test]
#[ignore = "explicit isolated Node stdio fixture and offline authorization"]
fn reader_refresh_hands_branch_ownership_to_tree_without_rekeying_sessions() {
    use crate::project_catalog::CatalogReader;
    use pion_native_dev::{agent_client::ReadOnlyPaths, read_only_owner::{OwnerState, ReadOnlyOwner}};
    use serde_json::json;
    use std::{cell::Cell, fs, path::PathBuf, thread, time::{Duration, Instant}};

    let project = |cwd: &str| json!({"kind":"project","cwd":cwd,"name":cwd});
    let worktree = |owner: &str, cwd: &str| json!({"kind":"worktree","projectCwd":owner,"cwd":cwd,"name":"main"});
    let session = |id: &str| json!({"kind":"session","cwd":LINKED,"path":format!("{LINKED}/saved/0.jsonl"),"id":id,"label":"Shared title"});
    let topology = |owner: &str| vec![project(MAIN), worktree(MAIN, MAIN), project(LINKED), worktree(owner, LINKED)];
    let mut pages = Vec::new();
    // A linked branch, an independent project, then linked to the original root.
    // Keep both project rows present, so their existing fold state is observable.
    for owner in [MAIN, LINKED, MAIN, MAIN] {
        pages.push(json!({"items":topology(owner),"terminal":false}));
        pages.push(json!({"items":[session("sdk-0")],"terminal":true}));
    }
    pages.push(json!({"items":topology(MAIN),"terminal":false}));
    pages.push(json!({"items":[session("replacement")],"terminal":false}));
    pages.push(json!({"items":[],"terminal":true}));
    pages.push(json!({"items":topology(MAIN),"terminal":true}));

    let node = PathBuf::from(std::env::var_os("PION_WIRE_TEST_NODE").expect("explicit Node"));
    let root = PathBuf::from(std::env::var_os("PION_CATALOG_TREE_TEST_ROOT").expect("fresh isolated fixture directory"));
    assert!(node.is_absolute() && root.is_absolute());
    fs::create_dir(&root).unwrap();
    fs::write(root.join("pages.json"), serde_json::to_vec(&pages).unwrap()).unwrap();
    let entry = root.join("peer.cjs");
    fs::write(&entry, CATALOG_TREE_PEER).unwrap();
    let paths = ReadOnlyPaths { node, entry: entry.clone(), runtime_entry: entry,
        user_data: root.join("profile"), sdk_agent_dir: root.join("sdk"),
        catalog_coding_root: None, catalog_ai_root: None, preview_executable: None,
        external_opener: None, node_pty_root: None, notification_executable: None };
    let mut owner = ReadOnlyOwner::new_interactive(17);
    owner.connect(paths).unwrap();
    let mut reader = CatalogReader::default();
    let tickets = Cell::new(100);
    let mut tree = Tree::demo();
    let mut adopt = |reader: &mut CatalogReader, tree: &mut Tree| {
        let revision = reader.revision();
        let deadline = Instant::now() + Duration::from_secs(5);
        while reader.revision() == revision {
            for event in owner.poll() { reader.observe(&event); }
            assert_ne!(owner.state(), OwnerState::Failed);
            assert_eq!(reader.notice(), None);
            if reader.revision() != revision { break; }
            reader.tick(&mut owner, &tickets, true);
            assert!(Instant::now() < deadline, "catalog peer page did not arrive");
            thread::sleep(Duration::from_millis(2));
        }
        let diff = reader.take_diff();
        let reconcile = diff.reconcile;
        let changed = tree.apply_project_catalog(reader.snapshot().unwrap(), &Default::default(), Some(&diff));
        (reconcile, changed)
    };
    adopt(&mut reader, &mut tree);
    adopt(&mut reader, &mut tree);
    let original = tree.catalog.as_ref().unwrap().worktrees[LINKED].sessions[0].key.clone();
    let target = tree.catalog_target(&original).unwrap().clone();
    let pressed = tree.rows().into_iter().find(|row| matches!(row, Row::Session { key, .. } if key == &original)).unwrap();
    tree.select(original.clone());
    let main_group = NodeKey::BackendProject(Rc::from(MAIN));
    let linked_group = NodeKey::BackendProject(Rc::from(LINKED));
    tree.toggle(linked_group.clone()); // destination already folded before migration

    for destination in [LINKED, MAIN] {
        reader.refresh();
        let (reconcile, changed) = adopt(&mut reader, &mut tree);
        assert!(reconcile && changed, "ownership migration must reconcile on its first page");
        let catalog = tree.catalog.as_ref().unwrap();
        assert_eq!(catalog.worktrees[LINKED].root.as_ref(), destination);
        for root in &catalog.roots {
            assert_eq!(root.branches.iter().any(|cwd| cwd.as_ref() == LINKED), root.cwd.as_ref() == destination);
        }
        let SessionKey::Backend { project: before_cwd, route: before_route } = &original else { unreachable!() };
        let current = &catalog.worktrees[LINKED].sessions[0].key;
        let SessionKey::Backend { project: after_cwd, route: after_route } = current else { unreachable!() };
        assert_eq!(current, &original);
        assert!(Rc::ptr_eq(before_cwd, after_cwd) && Rc::ptr_eq(before_route, after_route));
        assert_eq!(tree.selected(), Some(&original));
        assert_eq!(tree.catalog_target(&original), Some(&target));
        assert!(reader.contains(&target));
        assert!(tree.session_activation_enabled(&original));
        assert_eq!(tree.target_contains(&pressed, ""), destination == MAIN);
        assert_eq!(count(&tree, "", |row| matches!(row, Row::Group { key: NodeKey::BackendProject(_), .. })), 2);
        // Only the actual owning project controls this branch's visible rows.
        let owning = if destination == MAIN { main_group.clone() } else { linked_group.clone() };
        tree.toggle(owning.clone());
        assert_eq!(session_count(&tree), usize::from(destination == LINKED));
        tree.toggle(owning);
        let other = if destination == MAIN { linked_group.clone() } else { main_group.clone() };
        let visible = session_count(&tree);
        tree.toggle(other.clone());
        assert_eq!(session_count(&tree), visible, "the former/other project no longer owns the branch");
        tree.toggle(other);
        adopt(&mut reader, &mut tree); // real terminal Reader reconciliation
        assert_eq!(tree.target_contains(&pressed, ""), destination == MAIN);
    }

    // Same metadata on a new generation preserves the cached row projection
    // and the two production pure predicates used for press eligibility.
    let plan = tree.row_plan("", 1.);
    reader.refresh();
    for _ in 0..2 {
        assert!(!adopt(&mut reader, &mut tree).1);
        assert!(Rc::ptr_eq(&plan, &tree.row_plan("", 1.)));
        assert!(tree.session_activation_enabled(&original) && tree.target_contains(&pressed, ""));
    }
    reader.refresh();
    adopt(&mut reader, &mut tree);
    adopt(&mut reader, &mut tree); // new real SDK identity at the same path, before EOF
    assert!(tree.catalog_target(&original).is_none());
    assert!(!tree.session_activation_enabled(&original) && !tree.target_contains(&pressed, ""));
    assert!(tree.selected().is_none());
    assert!(reader.disproves(&target, reader.generation()));
    let replacement = tree.catalog.as_ref().unwrap().worktrees[LINKED].sessions[0].key.clone();
    assert_ne!(replacement, original);
    assert_eq!(tree.catalog_target(&replacement).unwrap().session_id.as_deref(), Some("replacement"));
    tree.select(replacement.clone());
    adopt(&mut reader, &mut tree);
    reader.refresh();
    adopt(&mut reader, &mut tree); // complete healthy scan removes the row
    assert!(tree.catalog_target(&replacement).is_none());
    assert!(!tree.session_activation_enabled(&replacement));
    assert!(tree.selected().is_none());
    assert_eq!(session_count(&tree), 0);

    drop(adopt);
    reader.retire();
    owner.request_shutdown();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !owner.close_observed() {
        owner.poll();
        assert_ne!(owner.state(), OwnerState::Failed);
        assert!(Instant::now() < deadline, "isolated catalog owner did not close");
        thread::sleep(Duration::from_millis(2));
    }
    assert!(!owner.is_pending());
    fs::remove_dir_all(root).unwrap();
}

const CATALOG_TREE_PEER: &str = r#"
const fs = require('node:fs');
const assert = require('node:assert/strict');
const path = require('node:path');
const pages = JSON.parse(fs.readFileSync(path.join(__dirname, 'pages.json')));
let buffer = Buffer.alloc(0), page = 0, stopped = false;
function send(value) {
  const body = Buffer.from(JSON.stringify(value)), header = Buffer.alloc(4);
  header.writeUInt32BE(body.length);
  fs.writeSync(1, Buffer.concat([header, body]));
}
function receive(request) {
  if (request.kind === 'desktop-hello') {
    send(request); send({kind:'desktop-selected',major:1,minor:0,families:['agent','control']});
  } else if (request.kind === 'desktop-accept') {
    send({kind:'ready',agentEnabled:true});
  } else if (request.kind === 'shutdown') {
    assert.equal(page, pages.length); stopped = true; send({kind:'stopped'});
  } else {
    assert.equal(request.kind, 'request');
    assert.equal(request.method, 'project.catalog');
    const next = pages[page++];
    assert(next);
    send({kind:'response',id:request.id,ok:true,value:{generation:request.params.generation,
      offset:request.params.offset,nextOffset:next.terminal ? null : request.params.offset + next.items.length,items:next.items}});
  }
}
process.stdin.on('data', chunk => {
  buffer = Buffer.concat([buffer, chunk]);
  while (buffer.length >= 4 && buffer.length >= 4 + buffer.readUInt32BE(0)) {
    const end = 4 + buffer.readUInt32BE(0);
    const frame = JSON.parse(buffer.subarray(4, end)); buffer = buffer.subarray(end); receive(frame);
  }
});
process.stdin.on('end', () => assert(stopped));
"#;
