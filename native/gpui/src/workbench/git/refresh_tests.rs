use super::*;
use crate::{agent_wire::Response, business_wire::BusinessScope, conversation_state::ConversationTarget};
use gpui::{AnyWindowHandle, WindowOptions};
use std::{cell::Cell, rc::Rc, time::{Duration, Instant}};

struct Split(Entity<GitPanel>);
impl Render for Split {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let graph = self.0.update(cx, |panel, cx| panel.dock_history(cx));
        div().size_full().flex().child(div().flex_1().min_w_0().h_full().child(self.0.clone()))
            .child(div().flex_1().min_w_0().h_full().child(graph))
    }
}

fn status(id: &str) -> Value {
    json!({"root":"/fixture", "stamp":"s", "revision":"r", "snapshotId":id, "branch":"main", "operation":"none",
        "files":[{"path":"src/a.rs", "kind":"modified", "unstaged":true, "staged":false, "conflicted":false,
            "additions":2, "deletions":1}], "totalFiles":1, "truncated":false, "mutationsEnabled":true})
}

fn reply(panel: &mut GitPanel, cx: &mut Context<GitPanel>, operation: &str, payload: Value) {
    let pending = panel.pending.as_ref().expect("a single pending request");
    assert_eq!(pending.params["operation"], operation);
    panel.receive(&Response { connection_epoch: 7, id: pending.ticket, ticket: pending.ticket,
        method: pending.method, result: Ok(json!({"payload":payload})) }, cx);
}

#[test]
fn review_panes_use_the_dock_height_and_wrap_in_a_narrow_split() {
    use gpui::{WindowBounds, bounds, point, size};
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        for (w, h, staged) in [(1150., 1080., false), (1150., 740., true), (410., 610., false)] {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds(point(px(0.), px(0.)), size(px(w), px(h))))),
                ..Default::default()
            };
            let win = cx.open_window(options, |window, cx| cx.new(|cx| {
                let mut panel = GitPanel::new(Rc::new(Cell::new(0)), window, cx);
                panel.set_dock(Some((true, false)), cx);
                panel.set_scope(BusinessScope { target: Some(ConversationTarget::new_session("/fixture".into())),
                    epoch: 7, selection: 1, active: true }, cx);
                let mut s: Status = serde_json::from_value(status("layout")).unwrap();
                for i in 1..60 {
                    s.files.push(FileRow { path: format!("src/{i}.rs"), ..s.files[0].clone() });
                }
                s.total_files = s.files.len();
                s.files[1].staged = staged;
                panel.status = Some(s);
                panel.review.select_file(SelectedFile { group: Group::Unstaged, path: "src/a.rs".into(), side: Some("unstaged") });
                panel.diff = Some(Diff { path: "src/a.rs".into(), scope: "unstaged".into(),
                    truncated: false, binary: false, selectable: true, review_receipt: Some("r".into()),
                    patch_digest: "a".repeat(64), patch_bytes: 300,
                    lines: (0..90).map(|i| DiffLine { id: i.to_string(), hunk_id: "h".into(),
                        kind: "add".into(), text: "+abc".into(), old_line: None, new_line: Some(i) }).collect() });
                panel
            })).unwrap();
            win.update(cx, |panel, window, _| {
                let tree = panel.review.tree_scroll.bounds();
                let diff = panel.review.diff_scroll.bounds();
                let outer = panel.review.scroll.max_offset().y;
                let height = window.viewport_size().height;
                assert!(panel.review.tree_scroll.max_offset().y > px(0.) && panel.review.diff_scroll.max_offset().y > px(0.),
                    "independent scrolling: {w}×{h} {tree:?} {diff:?} {outer:?}");
                if w > 600. {
                    assert!(tree.right() <= diff.left() && (tree.bottom() - diff.bottom()).abs() <= px(1.));
                    let footer = if staged { px(100.) } else { px(32.) };
                    assert!(outer <= px(1.) && height - diff.bottom() < footer,
                        "fill the dock: {w}×{h} {tree:?} {diff:?} {outer:?}");
                } else {
                    assert!(tree.bottom() < diff.top() && diff.size.height >= px(144.));
                    assert!(diff.bottom() <= height + outer,
                        "short split: {w}×{h} tree={tree:?} diff={diff:?} height={height:?} outer={outer:?} workspace={:?}", panel.review.scroll.bounds_for_item(1));
                }
            }).unwrap();
        }
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}

#[test]
fn git_auto_refresh_split_panes_retain_selection_and_retire_old_projects() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let mut panel = None;
        let win = cx.open_window(WindowOptions::default(), |window, cx| cx.new(|cx| {
            let entity = cx.new(|cx| GitPanel::new(Rc::new(Cell::new(0)), window, cx));
            panel = Some(entity.clone());
            Split(entity)
        })).unwrap();
        let panel = panel.unwrap();
        cx.to_async().spawn(async move |cx| {
            let scope = BusinessScope { target: Some(ConversationTarget::new_session("/fixture".into())),
                epoch: 7, selection: 1, active: true };
            let now = Instant::now();
            cx.update(|cx| panel.update(cx, |p, cx| {
                p.set_dock(Some((true, true)), cx);
                p.set_scope(scope.clone(), cx);
                p.refresh_visible(false, now, cx);
                assert!(p.pending.is_none());
                p.refresh_visible(true, now, cx);
                p.refresh_visible(true, now, cx);
                reply(p, cx, "status", status("one"));
                p.refresh_visible(true, now, cx);
                let head = "a".repeat(40);
                reply(p, cx, "history", json!({"page":{"root":"/fixture", "revision":"e".repeat(64),
                    "head":head, "currentBranch":"main", "refs":[], "nextCursor":null,
                    "commits":[{"hash":head,"parents":[],"subject":"first","author":"A","authoredAt":"2026-01-01T00:00:00Z"}]}}));
                assert_eq!(p.history.selected().unwrap().hash, head);
                p.select_review_file(Group::Unstaged, "src/a.rs", Some("unstaged"), cx);
                let mut diff = status("one");
                let lines: Vec<_> = (0..24).map(|i| json!({"id":format!("l{i}"), "hunkId":"h",
                    "kind": (["delete","add","context"][i % 3]), "oldLine":100000+i,"newLine":100000+i,
                    "text":"route(parent/root) 本轮结束后仍允许下一任务执行。".repeat(8)})).collect();
                diff.as_object_mut().unwrap().extend(json!({"path":"src/a.rs", "scope":"unstaged", "lines":lines,
                    "binary":false,"selectable":true,"reviewReceipt":"r","patchBytes":20,"patchDigest":"a".repeat(64)}).as_object().unwrap().clone());
                reply(p, cx, "diff", diff);
                p.refresh_visible(true, now, cx);
                assert!(p.pending.is_none());
            }));
            cx.update(|cx| AnyWindowHandle::from(win).update(cx, |_, window, cx| window.draw(cx).clear(cx)).unwrap());
            cx.update(|cx| panel.update(cx, |p, cx| {
                let scroll = &p.review.diff_scroll;
                for i in 1..=3 {
                    let row = scroll.bounds_for_item(i).unwrap();
                    assert!(row.size.height >= px(44.), "wrapped row {i}: {row:?}");
                    assert!(scroll.bounds_for_item(i + 1).unwrap().top() >= row.bottom());
                }
                p.review.worktrees_open = true;
                let later = Instant::now() + Duration::from_secs(6);
                p.refresh_visible(true, later, cx);
                reply(p, cx, "changes", status("one"));
                assert!(p.diff.is_some());
                p.refresh_visible(true, later, cx);
                assert_eq!(p.pending.as_ref().unwrap().params["args"]["view"], "worktrees");
                let mut trees = status("one");
                trees["worktrees"] = json!([{"cwd":"/fixture","name":"main","isMain":true,"gitBranch":"main"}]);
                trees["worktreeMutationsEnabled"] = json!(true);
                reply(p, cx, "changes", trees.clone());
                p.refresh_visible(true, later, cx);
                reply(p, cx, "worktrees", trees);
                assert_eq!(p.worktrees.len(), 1);
                p.refresh_visible(true, later, cx);
                assert!(crate::p4_git::history_request(p.pending.as_ref().unwrap()));
                reply(p, cx, "changes", json!({"root":"/fixture", "revision":"f".repeat(64)}));
                p.refresh_visible(true, later, cx);
                reply(p, cx, "history", json!({"page":{"root":"/fixture", "revision":"f".repeat(64),
                    "head":null, "currentBranch":"main", "refs":[], "nextCursor":null, "commits":[]}}));
                assert!(p.history.selected().is_none());
                p.open_branch_creator("/other", cx);
                assert!(!p.review.creating_branch);
                p.open_branch_creator("/fixture", cx);
                assert!(p.review.creating_branch && p.review.worktrees_open);
                assert!(p.pending.is_none() && p.confirmation.is_none());
            }));
            cx.update(|cx| AnyWindowHandle::from(win).update(cx, |_, window, cx| {
                window.draw(cx).clear(cx);
                let branch = panel.read(cx).branch.clone();
                branch.update(cx, |input, cx| input.set_value("feature/sidebar", window, cx));
            }).unwrap());
            cx.update(|cx| panel.update(cx, |p, cx| {
                p.propose_worktree("createWorktree", None, None, cx);
                let (operation, args) = p.confirmation.take().unwrap();
                assert_eq!(operation, "createWorktree");
                assert_eq!(args["branch"], "feature/sidebar");
                assert_eq!(args["snapshotId"], "one");
                assert!(p.pending.is_none());
                let later = Instant::now() + Duration::from_secs(6);
                p.display_invalidated(7);
                p.refresh_visible(true, later, cx);
                reply(p, cx, "changes", status("two"));
                p.refresh_visible(true, later, cx);
                reply(p, cx, "status", status("two"));
                let request = &p.pending.as_ref().unwrap().params;
                assert_eq!(request["operation"], "diff");
                assert_eq!(request["args"]["snapshotId"], "two");
                assert_eq!(request["args"]["path"], "src/a.rs");
                p.set_scope(BusinessScope { target: Some(ConversationTarget::new_session("/other".into())), selection: 2, ..scope }, cx);
                p.refresh_visible(true, later, cx);
                assert!(!p.review.creating_branch);
                reply(p, cx, "diff", Value::Null);
                assert!(p.diff.is_none() && p.status.is_none() && p.history.page.is_none() && p.notice.is_none());
                p.refresh_visible(true, later, cx);
                assert_eq!(p.pending.as_ref().unwrap().params["target"]["cwd"], "/other");
            }));
            cx.update(|cx| cx.quit());
        }).detach();
    });
}
