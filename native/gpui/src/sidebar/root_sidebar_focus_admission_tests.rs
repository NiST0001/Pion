//! Mount as a child of sidebar/mod.rs so the fixture can capture its private row key.
//! Exercises Root's actual request_chat dequeue/admission seam, without a backend or SDK.
use super::*;
use crate::glass_window::RootView;

#[test]
fn root_consumes_queued_sidebar_click_after_focus_loss() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let sidebar = SidebarState::default();
        let window = cx.open_window(gpui::WindowOptions::default(), |window, cx|
            cx.new(|cx| SidebarView::new(window, cx, sidebar.clone(), false))).unwrap();
        window.update(cx, |_, window, cx| {
            let target = ConversationTarget { cwd: "/fixture/Pion".into(),
                session_path: Some("/fixture/Pion/main/ComputerUse.jsonl".into()),
                session_id: Some("computer-use".into()) };
            let route = "session:/fixture/Pion/main/ComputerUse.jsonl\0computer-use".to_owned();
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            // Post-hit capture: preserve the exact row identity and payload the
            // sidebar admitted. No new source or target is derived in Root.
            sidebar.borrow_mut().request_chat = Some(SidebarChatRequest { latest: None,
                key: SessionKey::Backend { project: Rc::from(target.cwd.as_str()), route: Rc::from(route.as_str()) },
                catalog: Some((target.clone(), "ComputerUse".into())), route: Some(route.clone()),
            });
            window.blur(cx);
            assert!(!window.is_window_active(), "headless represents the deferred inactive frame");
            assert!(!window.is_visible(), "hidden presentation must stay hidden");
            let (request, exposed) = RootView::take_sidebar_chat_request(&sidebar, false, window, cx);
            assert!(exposed, "an admitted click survives inactive/hidden presentation at Root consumption");
            let admitted = request.expect("Root delivers the queued click once");
            assert_eq!(admitted.catalog, Some((target, "ComputerUse".into())));
            assert_eq!(admitted.route.as_deref(), Some(route.as_str()));
            assert!(sidebar.borrow().request_chat.is_none());
            let (request, exposed) = RootView::take_sidebar_chat_request(&sidebar, false, window, cx);
            assert!(request.is_none());
            assert!(exposed, "the same admission remains available for pending sidebar drain");
            sidebar.borrow_mut().request_chat = Some(admitted);
            let (request, exposed) = RootView::take_sidebar_chat_request(&sidebar, true, window, cx);
            assert!(request.is_some(), "structural rejection still uses the original request path");
            assert!(!exposed, "a real modal/closing/IME structural block still stops delivery");
            assert!(!window.is_window_active() && !window.is_visible(), "business intent never enables hidden controls");
        }).unwrap();
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}
