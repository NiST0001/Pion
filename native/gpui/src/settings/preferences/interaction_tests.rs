use super::*;
use gpui::{AnyWindowHandle, WindowOptions};
use std::cell::RefCell;

struct Mounted { panel: Entity<PreferencesPanel>, _subscriptions: Vec<Subscription> }
impl Render for Mounted {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.panel.clone())
    }
}
fn display() -> Value {
    json!({"display":{"version":1,"state":"ready","themeId":"dark","visibility":{},"layout":null,"preferences":{},
        "preserved":{"favorites":0,"sort":0,"reading":0,"unsupported":[]}}})
}
fn response(request: &BusinessRequest, epoch: u64, payload: Value) -> Response {
    let mut envelope = request.params.clone();
    envelope.as_object_mut().unwrap().remove("args");
    envelope["payload"] = payload;
    Response { id: request.ticket, ticket: request.ticket, connection_epoch: epoch, method: request.method, result: Ok(envelope) }
}
#[test]
fn settings_headless_preferences_last_read_and_confirmed_write_navigation() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let requests = Rc::new(RefCell::new(Vec::<BusinessRequest>::new()));
        let displays = Rc::new(Cell::new(0));
        let captured = requests.clone();
        let events = displays.clone();
        let mut panel = None;
        let win = cx.open_window(WindowOptions::default(), |window, cx| cx.new(|cx| {
            let view = cx.new(|cx| PreferencesPanel::new(Rc::new(Cell::new(0)), NativePalette::default(), window, cx));
            let subscriptions = vec![
                cx.subscribe(&view, move |_, _, request: &BusinessRequest, _| captured.borrow_mut().push(request.clone())),
                cx.subscribe(&view, move |_, _, event: &PreferencesEvent, _| {
                    if matches!(event, PreferencesEvent::Display { .. }) { events.set(events.get() + 1); }
                }),
            ];
            panel = Some(view.clone());
            Mounted { panel: view, _subscriptions: subscriptions }
        })).unwrap();
        let panel = panel.unwrap();
        cx.to_async().spawn(async move |cx| {
            // Separate actual App turns: emitted events run after the originating update.
            macro_rules! step { ($body:expr) => { cx.update($body) }; }
            let scope = BusinessScope { target: None, epoch: 7, selection: 1, active: true };
            step!(|cx| panel.update(cx, |p, cx| { p.set_scope(scope.clone(), cx); p.set_page(PreferencesPage::General, cx); }));
            let first = requests.borrow().last().unwrap().clone();
            let input = step!(|cx| panel.read(cx).editors[1].input.clone());
            step!(|cx| panel.update(cx, |p, cx| { p.refresh(cx); p.refresh(cx); p.set_scope(scope.clone(), cx); }));
            assert_eq!(requests.borrow().len(), 1);
            step!(|cx| panel.update(cx, |p, cx| { assert!(p.receive(&response(&first, 7, display()), cx)); }));
            let last = requests.borrow().last().unwrap().clone();
            assert!(last.ticket > first.ticket);
            step!(|cx| panel.update(cx, |p, cx| { assert!(p.receive(&response(&last, 7, display()), cx)); }));
            step!(|cx| {
                assert!(panel.read(cx).pending.is_none(), "explicit refreshes merge to one final read");
                assert_eq!(panel.read(cx).editors[1].input.entity_id(), input.entity_id());
            });
            let edit = |index: usize, text: &str, cx: &mut gpui::App| {
                let editor = panel.read(cx).editors[index].input.clone();
                AnyWindowHandle::from(win).update(cx, |_, window, cx| {
                    editor.update(cx, |state, cx| {
                        let end = state.value().len();
                        state.replace_text_in_range(Some(0..end), text, window, cx);
                    });
                }).unwrap();
            };
            let count = requests.borrow().len();
            step!(|cx| edit(2, "3", cx));
            assert_eq!(requests.borrow().len(), count);
            step!(|cx| edit(2, "35", cx));
            let first_write = requests.borrow().last().unwrap().clone();
            assert_eq!(first_write.params["args"]["patch"], json!({"historyNavMaxVisible":35}));
            step!(|cx| edit(1, "1", cx));
            step!(|cx| edit(1, "16", cx));
            step!(|cx| edit(2, "40", cx));
            assert_eq!(requests.borrow().len(), count + 1);
            step!(|cx| panel.update(cx, |p, cx| { p.receive(&response(&first_write, 7, display()), cx); }));
            let latest = requests.borrow().last().unwrap().clone();
            assert_eq!(latest.params["args"]["patch"], json!({"historyNavGap":16,"historyNavMaxVisible":40}));
            let mut receipt = display();
            receipt["display"]["preferences"] = latest.params["args"]["patch"].clone();
            step!(|cx| panel.update(cx, |p, cx| {
                p.receive(&response(&latest, 7, receipt), cx);
                assert!(!p.editors[1].dirty && !p.editors[2].dirty && p.pending.is_none());
            }));
            for operation in ["theme.set", "display.set"] {
                step!(|cx| panel.update(cx, |p, cx| p.submit(operation, json!({}), cx)));
                let write = requests.borrow().last().unwrap().clone();
                assert_eq!(write.params["operation"], operation);
                step!(|cx| panel.update(cx, |p, cx| p.set_page(PreferencesPage::About, cx)));
                let before = displays.get();
                step!(|cx| panel.update(cx, |p, cx| { assert!(p.receive(&response(&write, 7, display()), cx)); }));
                assert_eq!(displays.get(), before + 1, "confirmed {operation} survives category navigation");
                let next = requests.borrow().last().unwrap().clone();
                assert_eq!(next.params["operation"], "about");
                step!(|cx| panel.update(cx, |p, cx| { p.rejected(next.ticket, cx); p.set_page(PreferencesPage::General, cx); }));
                let read = requests.borrow().last().unwrap().clone();
                step!(|cx| panel.update(cx, |p, cx| { p.receive(&response(&read, 7, display()), cx); }));
            }
            step!(|cx| panel.update(cx, |p, cx| p.submit("theme.set", json!({}), cx)));
            let write = requests.borrow().last().unwrap().clone();
            step!(|cx| panel.update(cx, |p, cx| p.set_scope(BusinessScope { epoch: 8, ..scope }, cx)));
            let before = displays.get();
            step!(|cx| panel.update(cx, |p, cx| { assert!(p.receive(&response(&write, 7, display()), cx)); }));
            assert_eq!(displays.get(), before, "old connection confirmation is retired");
            let read = requests.borrow().last().unwrap().clone();
            let mut failure = response(&read, 8, Value::Null);
            failure.result = Err("fixture failure".into());
            step!(|cx| panel.update(cx, |p, cx| { assert!(p.receive(&failure, cx)); }));
            step!(|cx| panel.update(cx, |p, cx| {
                assert!(p.pending.is_none() && !p.rename_enabled());
                p.set_scope(BusinessScope { epoch: 8, selection: 2, active: true,
                    target: Some(crate::conversation_state::ConversationTarget {
                        cwd: "/work".into(), session_path: Some("/sessions/a.jsonl".into()), session_id: Some("a".into()),
                    }) }, cx);
                p.set_page(PreferencesPage::Session, cx);
                assert!(p.rename_enabled() && !p.session_enabled());
            }));
            let session = requests.borrow().last().unwrap().clone();
            step!(|cx| panel.update(cx, |p, cx| {
                assert_eq!(session.params["operation"], "session.read");
                p.receive(&response(&session, 8, json!({"active":false,"sessionName":"标题"})), cx);
                assert!(p.rename_enabled() && !p.session_enabled());
            }));
            step!(|cx| AnyWindowHandle::from(win).update(cx, |_, window, cx| window.draw(cx).clear(cx)).unwrap());
            step!(|cx| cx.quit());
        }).detach();
    });
}
