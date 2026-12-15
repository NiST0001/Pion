//! Actual mounted settings entities; transport is an in-memory envelope sink.
use super::*;
use gpui::{AnyWindowHandle, WindowOptions, WindowBounds, bounds, size};
use std::cell::RefCell;

struct Mounted {
    workbench: Entity<BusinessWorkbench>,
    _subscription: Subscription,
}
impl Render for Mounted {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.workbench.clone())
    }
}

#[test]
fn settings_headless_mount_navigation_reads_and_input_gate() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let mut mounted = None;
        let win = cx.open_window(WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds(gpui::point(px(0.), px(0.)), size(px(680.), px(480.))))),
            ..Default::default()
        }, |window, cx| cx.new(|cx| {
            let auth = cx.new(|cx| crate::backend_interactions::InteractionPanel::new(window, cx));
            let workbench = cx.new(|cx| BusinessWorkbench::new(Rc::new(Cell::new(0)), auth, window, cx));
            let requests = Rc::new(RefCell::new(Vec::new()));
            let sink = requests.clone();
            let subscription = cx.subscribe(&workbench, move |_, _, request: &BusinessRequest, _| sink.borrow_mut().push(request.clone()));
            mounted = Some((workbench.clone(), requests.clone()));
            Mounted { workbench, _subscription: subscription }
        })).unwrap();
        let (workbench, requests) = mounted.unwrap();
        cx.to_async().spawn(async move |cx| {
            macro_rules! step { ($body:expr) => { cx.update($body) }; }
            macro_rules! draw { () => { step!(|cx| AnyWindowHandle::from(win).update(cx, |_, window, cx| { window.draw(cx).clear(cx); assert!(window.viewport_size().width > px(0.) && window.viewport_size().height > px(0.)); }).unwrap()) }; }
            let scope = BusinessScope { target: Some(pion_native_dev::conversation_state::ConversationTarget::new_session("/fixture".into())), epoch: 7, selection: 1, active: true };
            // The connection reads the switch once, before any pane is presented.
            let creation_scope = models_settings_scope(&scope);
            step!(|cx| workbench.update(cx, |p, cx| {
                p.set_input_enabled(false, cx);
                p.set_creation_scope(creation_scope.clone(), cx);
                assert!(!p.scope().active);
            }));
            let initial = requests.borrow()[0].clone();
            assert!(settings_read(&initial) && initial.params["domain"] == "creation" && initial.params["target"].is_null());
            step!(|cx| workbench.update(cx, |p, cx| {
                p.set_scope(scope.clone(), cx);
                p.set_creation_scope(creation_scope, cx);
                p.set_input_enabled(true, cx);
                let mut reply = Response { id: initial.ticket, ticket: initial.ticket, connection_epoch: 6, method: initial.method,
                    result: Ok(serde_json::json!({"payload":{"settings":{"installed":true,"enabled":true,"recentLimit":8}}})) };
                p.receive(&reply, cx);
                assert!(p.accepts(&initial, cx));
                reply.connection_epoch = 7;
                p.receive(&reply, cx);
                assert!(!p.accepts(&initial, cx));
                assert_eq!(p.creation.read(cx).available(), cfg!(feature = "creation"));
            }));
            assert_eq!(requests.borrow().len(), 1);
            for (page, domain, operation) in [
                (Destination::General, "preferences", "read"),
                (Destination::Session, "preferences", "session.read"),
                (Destination::Appearance, "preferences", "read"),
                (Destination::Models, "models", "snapshot"),
                (Destination::Providers, "models", "snapshot"),
                (Destination::Subagents, "models", "snapshot"),
                (Destination::Capabilities, "capabilities", "snapshot"),
                (Destination::Security, "capabilities", "trust.get"),
                (Destination::Questions, "capabilities", "question.get"),
                (Destination::Notifications, "notifications", "settings"),
                (Destination::Plugins, "plugins", "snapshot"),
                (Destination::Usage, "usage", "settings"),
                (Destination::About, "preferences", "about"),
                (Destination::Diagnostics, "preferences", "diagnostics.read"),
            ] {
                requests.borrow_mut().clear();
                step!(|cx| workbench.update(cx, |p, cx| p.set_destination(Some(page), cx)));
                draw!();
                assert!(requests.borrow().iter().any(|r| r.params["domain"] == domain && r.params["operation"] == operation), "{page:?}: {:?}", requests.borrow());
                assert!(requests.borrow().iter().all(settings_read), "category opening only emits reads");
                let before = requests.borrow().len();
                let preferences = step!(|cx| workbench.read(cx).preferences.clone());
                step!(|cx| workbench.update(cx, |p, cx| { p.set_input_enabled(false, cx); p.set_scope(scope.clone(), cx); p.set_input_enabled(true, cx); }));
                draw!();
                assert_eq!(requests.borrow().len(), before);
                step!(|cx| assert_eq!(workbench.read(cx).preferences.entity_id(), preferences.entity_id()));
                // Independent initial reads may continue after another lane fails;
                // the failed operation itself must stay settled without a retry.
                let mut failed = std::collections::BTreeSet::new();
                let mut operations = std::collections::BTreeSet::new();
                loop {
                    let next = requests.borrow().iter().find(|request| !failed.contains(&request.ticket)).cloned();
                    let Some(request) = next else { break; };
                    let operation = (request.params["domain"].as_str().unwrap().to_owned(), request.params["operation"].as_str().unwrap().to_owned());
                    assert!(operations.insert(operation), "{page:?}: failed operation was resent: {request:?}");
                    failed.insert(request.ticket);
                    let response = Response { id: request.ticket, ticket: request.ticket, connection_epoch: 7,
                        method: request.method, result: Err("fixture read failure".into()) };
                    step!(|cx| workbench.update(cx, |p, cx| p.receive(&response, cx)));
                }
                let settled = requests.borrow().len();
                draw!();
                assert_eq!(requests.borrow().len(), settled, "{page:?}: settled reads stay quiet");
            }
            // Like the shell, change destinations before activating the selected scope.
            requests.borrow_mut().clear();
            step!(|cx| workbench.update(cx, |p, cx| {
                p.set_scope(BusinessScope { active: false, ..scope.clone() }, cx);
                p.set_destination(Some(Destination::Archive), cx);
                p.set_scope(scope.clone(), cx);
            }));
            draw!();
            assert_eq!(requests.borrow().len(), 1);
            let archive = requests.borrow()[0].clone();
            assert_eq!(archive.params["domain"], "sessions");
            assert_eq!(archive.params["operation"], "snapshot");
            step!(|cx| assert!(workbench.read(cx).accepts(&archive, cx)));
            requests.borrow_mut().clear();
            step!(|cx| workbench.update(cx, |p, cx| {
                p.set_destination(None, cx);
                p.set_dock(None, true, false, cx);
            }));
            let first = requests.borrow()[0].clone();
            assert_eq!(first.params["domain"], "tasks");
            assert_eq!(first.params["operation"], "snapshot");
            assert_eq!(first.params["target"]["selectionRevision"], 1);
            step!(|cx| workbench.update(cx, |p, cx| {
                for selection in [2, 3] {
                    p.set_scope(BusinessScope { selection, ..scope.clone() }, cx);
                }
                assert!(!p.accepts(&first, cx));
            }));
            assert_eq!(requests.borrow().len(), 1);
            step!(|cx| workbench.update(cx, |p, cx| p.rejected(first.ticket, cx)));
            assert_eq!(requests.borrow().len(), 2);
            let last = requests.borrow()[1].clone();
            assert_eq!(last.params["target"]["selectionRevision"], 3);
            step!(|cx| workbench.update(cx, |p, cx| {
                p.set_dock(None, false, false, cx);
                assert!(!p.accepts(&last, cx));
                p.rejected(last.ticket, cx);
            }));
            assert_eq!(requests.borrow().len(), 2);
            requests.borrow_mut().clear();
            step!(|cx| workbench.update(cx, |p, cx| p.set_dock(None, false, true, cx)));
            let global = requests.borrow()[0].clone();
            assert_eq!(global.params["domain"], "usage");
            assert_eq!(global.params["operation"], "settings");
            assert!(global.params["target"].is_null());
            step!(|cx| workbench.update(cx, |p, cx| {
                p.set_scope(scope.clone(), cx);
                assert!(p.accepts(&global, cx));
                p.receive(&Response { id: global.ticket, ticket: global.ticket, connection_epoch: 7,
                    method: global.method, result: Ok(serde_json::json!({"payload":{
                        "backgroundCollectionEnabled":false,"startDay":1
                    }})) }, cx);
            }));
            let overview = requests.borrow()[1].clone();
            assert_eq!(overview.params["operation"], "overview");
            assert!(overview.params["target"].is_null());
            step!(|cx| workbench.update(cx, |p, cx| {
                assert!(p.accepts(&overview, cx));
                p.set_dock(None, false, false, cx);
                assert!(!p.accepts(&overview, cx));
                p.rejected(overview.ticket, cx);
            }));
            assert_eq!(requests.borrow().len(), 2);
            step!(|cx| workbench.update(cx, |p, cx| {
                p.set_dock(None, false, true, cx);
                p.set_dock(None, false, true, cx);
            }));
            assert_eq!(requests.borrow().len(), 3);
            let reopened = requests.borrow()[2].clone();
            assert_eq!(reopened.params["operation"], "settings");
            step!(|cx| workbench.update(cx, |p, cx| {
                p.receive(&Response { id: reopened.ticket, ticket: reopened.ticket, connection_epoch: 7,
                    method: reopened.method, result: Ok(serde_json::json!({"payload":{
                        "backgroundCollectionEnabled":true,"startDay":1
                    }})) }, cx);
            }));
            assert_eq!(requests.borrow().len(), 4);
            assert_eq!(requests.borrow()[3].params["operation"], "overview");
            step!(|cx| workbench.update(cx, |p, cx| {
                p.owner_closed(7, cx);
                assert!(!p.creation_scope().active);
            }));
            requests.borrow_mut().clear();
            step!(|cx| workbench.update(cx, |p, cx| {
                p.set_creation_scope(BusinessScope { epoch: 8, ..models_settings_scope(&scope) }, cx);
            }));
            let retry = requests.borrow()[0].clone();
            step!(|cx| workbench.update(cx, |p, cx| {
                assert!(p.accepts(&retry, cx));
                p.rejected(retry.ticket, cx);
                assert!(!p.accepts(&retry, cx));
            }));
            assert_eq!(requests.borrow().len(), 1);
            step!(|cx| cx.quit());
        }).detach();
    });
}
