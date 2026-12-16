//! Per-pane controls and drafts, shared project replies.
use super::*;

impl CreationPanel {
    pub(crate) fn route(&self) -> CreationPage {
        match self.page() {
            CreationPage::Permissions => CreationPage::Home,
            page => page,
        }
    }

    pub(crate) fn sibling(&self, tickets: Rc<Cell<u64>>) -> Self {
        let mut pane = Self::new(tickets);
        pane.palette = self.palette;
        pane.settings = self.settings.clone();
        pane.wire.set_scope(self.wire.scope().clone());
        #[cfg(feature = "creation")]
        pane.hover.set_scope(self.wire.scope().clone());
        pane.copy_project(&self.data);
        pane
    }

    pub(crate) fn forward_link(&mut self, from: CreationPage, target: &Entity<Self>, cx: &mut Context<Self>) {
        target.update(cx, |other, cx| {
            #[cfg(feature = "creation")]
            if self.page == CreationPage::Nodes && !self.selected.is_empty() {
                other.locate_node(&self.selected, cx);
            } else if !self.selected.is_empty() {
                other.switch_page(self.page, &self.selected, None);
            } else if self.page == CreationPage::Video && let Some(position) = self.video_position() {
                other.show_jobs(false);
                other.locate_generation(label(&position["sequenceId"]), label(&position["trackId"]));
            }
            if self.route() == CreationPage::Home {
                if self.page != other.page { other.switch_page(self.page, "", None); }
                other.form["projectsOpen"] = self.form["projectsOpen"].take();
            }
            cx.notify();
        });
        self.mount_page(from, false, cx);
    }

    fn copy_project(&mut self, source: &Value) {
        for key in ["project", "entry", "entries", "recent", "assetFolders", "nodeOutputs", "videoPosition",
            "grants", "canUndo", "canRedo", "lastEdit"] {
            if let Some(value) = source.get(key) { self.data[key] = value.clone(); }
        }
    }

    pub(crate) fn share_reply(&mut self, payload: &Value, cx: &mut Context<Self>) {
        if let Some(settings) = payload.get("settings") {
            self.settings = settings.clone();
            if !self.available() { self.release(); }
        } else if let Some(project) = payload.get("project") {
            if project["id"] != self.data["project"]["id"] {
                self.switch_page(self.page, "", project["id"].as_str());
            } else if self.editing_entity() {
                if let (Some(id), Some(revision)) = (project["id"].as_str(), project["revision"].as_u64()) {
                    self.project_changed(id, revision, cx);
                }
                return;
            }
            #[cfg(feature = "creation")]
            self.accept_nodes("open", project);
            self.copy_project(payload);
        } else if self.page == CreationPage::Permissions && let Some(people) = payload["people"].as_array() {
            self.people = people.clone();
        } else if payload.get("entries").is_some() || payload.get("grants").is_some() {
            self.copy_project(payload);
        } else { return; }
        cx.notify();
    }
}

#[cfg(all(test, feature = "creation"))]
#[test]
fn split_editors_share_the_first_open_and_route_replies_back_to_their_own_controls() {
    use crate::{backend_interactions::InteractionPanel, business_workbench::BusinessWorkbench};
    use CreationPage::{Assets, Entities};
    use gpui::{AnyWindowHandle, WindowBounds, WindowOptions, bounds, size};
    use std::cell::RefCell;

    struct Pair(Entity<BusinessWorkbench>);
    impl Render for Pair {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().flex().children(self.0.read(cx).creation_panes().into_iter().map(|(_, panel)|
                div().flex_1().min_w_0().h_full().child(panel)))
        }
    }
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let mut workbench = None;
        let win = cx.open_window(WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds(Default::default(), size(px(1400.), px(840.))))),
            ..Default::default()
        }, |window, cx| {
            let auth = cx.new(|cx| InteractionPanel::new(window, cx));
            let view = cx.new(|cx| BusinessWorkbench::new(Default::default(), auth, window, cx));
            workbench = Some(view.clone());
            let pair = cx.new(|_| Pair(view));
            cx.new(|cx| gpui_base::Root::new(pair, window, cx))
        }).unwrap();
        let view = workbench.unwrap();
        let requests = Rc::new(RefCell::new(Vec::new()));
        let sink = requests.clone();
        let _sub = cx.subscribe(&view, move |_, r: &BusinessRequest, _| sink.borrow_mut().push(r.clone()));
        let reply = |op: &str, payload: Value, cx: &mut App| {
            let req = requests.borrow_mut().pop().unwrap();
            assert_eq!(req.params["operation"], op);
            assert!(requests.borrow().is_empty());
            view.update(cx, |p, cx| p.receive(&Response { connection_epoch: 1, ticket: req.ticket, id: req.ticket,
                method: req.method, result: Ok(json!({"payload":payload})) }, cx));
        };
        let pages = |pages: &[CreationPage], cx: &mut App| view.update(cx, |p, cx| p.set_creation_pages(pages, cx));
        view.update(cx, |p, cx| p.set_creation_scope(BusinessScope { target: None, epoch: 1, selection: 1, active: true }, cx));
        reply("settings", json!({"settings":{"installed":true,"enabled":true}}), cx);
        pages(&[CreationPage::Home, Entities], cx);
        pages(&[Assets, CreationPage::Home, Entities], cx);
        reply("home", json!({"entries":[{"id":"a","openedAt":1}]}), cx);
        let project = |revision| json!({"project":{"id":"a","name":"剪辑","revision":revision,"assets":[],"entities":[],"types":[]}});
        reply("open", project(5), cx);
        pages(&[Assets, Entities], cx);
        let panel = |page, cx: &App| view.read(cx).creation_panes().into_iter().find(|&(p, _)| p == page).unwrap().1;
        let assets = panel(Assets, cx);
        let entities = panel(Entities, cx);
        assert_ne!(assets, entities);
        assert_eq!(assets.read(cx).data["project"]["revision"], 5);
        AnyWindowHandle::from(win).update(cx, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        }).unwrap();
        entities.update(cx, |p, _| p.selected = "local".into());
        assets.update(cx, |p, cx| p.send("save", json!({}), cx));
        pages(&[Entities, Assets], cx);
        assert!(entities.read(cx).ready() && !assets.read(cx).ready());
        reply("save", project(6), cx);
        assert_eq!(panel(Entities, cx), entities);
        assert_eq!(entities.read(cx).selected, "local");
        assert_eq!(entities.read(cx).data["project"]["revision"], 6);
        assert!(assets.read(cx).ready());
        view.update(cx, |w, cx| w.creation_changed("a", 7, cx));
        reply("open", project(7), cx);
        assert_eq!(entities.read(cx).data["project"]["revision"], 7);
        assert_eq!(assets.read(cx).data["project"]["revision"], 7);

        let links = Rc::new(RefCell::new(Vec::new()));
        let log = links.clone();
        let _link = cx.subscribe(&view, move |_, link: &crate::business_workbench::CreationLink, _|
            log.borrow_mut().push((link.from, link.to)));
        assets.update(cx, |p, cx| p.open_project("a", Entities, "actor", cx));
        reply("open", project(7), cx);
        assert_eq!(links.take(), [(Assets, Entities)]);
        assert_eq!(assets.read(cx).page(), Assets);
        assert_eq!(entities.read(cx).selected, "actor");
        pages(&[Entities], cx);
        assert!(!assets.read(cx).enabled);
        assert!(requests.borrow().is_empty());
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}
