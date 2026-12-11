use super::*;
use gpui::{AppContext, WindowOptions};
use serde_json::json;

#[test]
fn newer_interaction_push_retires_captured_snapshot_for_both_domains() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.open_window(WindowOptions::default(), |window, cx| {
            let panel = cx.new(|cx| InteractionPanel::new(window, cx));
            panel.update(cx, |view, cx| {
                view.set_scope("/work".into(), Some("/sdk/a.jsonl".into()), 1, 1, true, cx);
                for kind in [InteractionKind::Permissions, InteractionKind::Questions] {
                    let old = view.snapshot_receipt(kind).unwrap();
                    let push = json!([]);
                    match kind {
                        InteractionKind::Permissions => view.update_permissions(1, &push, cx),
                        InteractionKind::Questions => view.update_questions(1, &push, cx),
                    }
                    // Even an empty authoritative push retires an older query;
                    // a late snapshot must not resurrect resolved requests.
                    assert!(!view.apply_snapshot(&old, &json!([{"id":"resolved","cwd":"/work",
                        "sessionPath":"/sdk/a.jsonl"}]), cx));
                    let current = view.snapshot_receipt(kind).unwrap();
                    assert!(view.apply_snapshot(&current, &push, cx));
                    assert!(!view.apply_snapshot(&current, &push, cx));
                }
            });
            panel
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}
