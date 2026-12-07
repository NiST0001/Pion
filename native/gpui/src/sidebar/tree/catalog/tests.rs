use super::*;
use super::super::{SessionFilter, SessionSort};
use crate::{project_catalog::{CatalogProject, CatalogSession}, sidebar::organizer::{OrganizerFolder, OrganizerLayout, OrganizerPlacement}};

const MAIN: &str = "/fixture/project-1";
const LINKED: &str = "/fixture/linked";
const START: &str = "/fixture/project-0";
const OUTSIDE: &str = "/fixture/unregistered";
const DRAFT: &str = "local-draft:12345678-1234-4abc-8def-1234567890ab";

fn branch(cwd: &str, name: &str, count: usize) -> CatalogBranch {
    CatalogBranch { cwd: cwd.into(), name: name.into(), unavailable: false,
        sessions: (0..count).map(|i| CatalogSession {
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
    (ProjectCatalog { projects: roots }, organizations)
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
fn all_registered_projects_and_exact_worktrees_render_from_a_non_target_start() {
    let (catalog, mut organizations) = fixture();
    let mut tree = Tree::demo();
    tree.set_backend_sessions(START, vec![]);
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
        assert!(tree.registered_session(key).is_none() && tree.organizer_path(key).is_none());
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
    tree.set_backend_sessions(LINKED, vec![]);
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
    tree.set_backend_sessions(START, vec![]);
    for (unavailable, topology_unavailable) in [(true, false), (false, true)] {
        catalog.projects[1].topology_unavailable = topology_unavailable;
        catalog.projects[1].branches[1].unavailable = unavailable;
        assert!(tree.set_project_catalog(&catalog, &organizations));
        let key = row_key(&tree, "shared title", LINKED);
        assert!(tree.session_activation_enabled(&key));
        assert!(tree.registered_session(&key).is_none());
        tree.select(key);
        assert_eq!(tree.selected_catalog_target(""), Some((target.clone(), "Shared title".into())));
        let hint = if unavailable { "会话暂不可用" } else { "分支目录暂不可用" };
        assert_eq!(count(&tree, "", |row| matches!(row, Row::Group { name, .. } if name.ends_with(hint))), 1);
    }
}

#[test]
fn catalog_open_keeps_the_clicked_rows_original_slot_before_active_list_ack() {
    let (catalog, organizations) = fixture();
    let mut tree = Tree::demo();
    tree.set_backend_sessions(START, vec![]);
    tree.set_project_catalog(&catalog, &organizations);
    let key = row_key(&tree, "saved 5", LINKED);
    let SessionKey::Backend { route, .. } = &key else { panic!("catalog route"); };
    let snapshot = |tree: &Tree| tree.rows().into_iter().filter_map(|row| match row {
        Row::Session { key, depth, .. } => Some((key, depth)),
        _ => None,
    }).collect::<Vec<_>>();
    let before = snapshot(&tree);
    tree.select(key.clone());
    // Same accepted target now also has an editor route, but its scoped
    // metadata GET has yet to arrive. That overlay adds no geometry.
    tree.set_backend_sessions(LINKED, vec![(route.to_string(), "Saved 5".into())]);
    tree.select_backend_route(Some(route.as_ref()));
    assert_eq!(snapshot(&tree), before);
    assert_eq!(tree.selected(), Some(&key));
    let rows = catalog.projects[1].branches[1].sessions.iter().map(|row| (
        format!("session:{}\0{}", row.target.session_path.as_deref().unwrap(), row.target.session_id.as_deref().unwrap()),
        row.label.clone(),
    )).collect();
    tree.set_backend_sessions(LINKED, rows);
    assert!(tree.set_backend_sessions_listed(LINKED, true));
    assert_eq!(snapshot(&tree), before);
}

#[test]
fn only_positive_active_list_replaces_directory_and_drafts_stay_local() {
    let (catalog, organizations) = fixture();
    let mut tree = Tree::demo();
    tree.set_project_catalog(&catalog, &organizations);
    tree.set_backend_sessions(MAIN, vec![]);
    tree.merge_backend_local_drafts(&[DRAFT.into()]);
    assert_eq!(session_count(&tree), 20);
    assert!(tree.select_backend_route(Some(DRAFT)));
    assert_eq!(tree.selected_catalog_target(""), None);
    assert!(!tree.set_backend_sessions_listed(LINKED, true));
    assert_eq!(session_count(&tree), 20);
    let key = row_key(&tree, "shared title", MAIN);
    let SessionKey::Backend { route, .. } = &key else { panic!("catalog route"); };
    tree.set_backend_sessions(MAIN, vec![(route.to_string(), "New active title".into())]);
    assert_eq!(session_count(&tree), 20);
    assert!(tree.set_backend_sessions_listed(MAIN, true));
    assert_eq!(session_count(&tree), 9); // One newer row, seven linked, one draft.
    tree.select(key);
    assert_eq!(tree.selected_catalog_target("").unwrap().1, "New active title");
    tree.set_backend_sessions(MAIN, vec![]);
    assert_eq!(session_count(&tree), 8);
    assert!(tree.selected().is_none());
    tree.set_backend_sessions(OUTSIDE, vec![("legacy".into(), "Isolated".into())]);
    assert_eq!(count(&tree, "", |r| matches!(r, Row::Group { key: NodeKey::BackendProject(_), .. })), 13);
    assert_eq!(session_count(&tree), 20);
    tree.select_backend_route(Some("legacy"));
    assert_eq!(tree.selected_catalog_target(""), None);
}
