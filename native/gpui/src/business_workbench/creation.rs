//! Retain an editor per simultaneous creation pane. The first editor also
//! owns module settings; each request returns to the editor that issued it.
use super::*;
use crate::creation::{CreationPage, CreationPanel};
use gpui::App;

type Panel = Entity<CreationPanel>;

pub(crate) struct CreationLink {
    pub from: CreationPage,
    pub to: CreationPage,
}
impl EventEmitter<CreationLink> for BusinessWorkbench {}

pub(super) struct CreationDock {
    tickets: Rc<Cell<u64>>,
    panels: Vec<Panel>,
    visible: Vec<(CreationPage, usize)>,
}

impl CreationDock {
    pub(super) fn new(tickets: Rc<Cell<u64>>, main: Panel) -> Self {
        Self { tickets, panels: vec![main], visible: Vec::new() }
    }

    pub(super) fn extra(&self) -> &[Panel] { &self.panels[1..] }

    pub(super) fn bind(&mut self, scope: BusinessScope, cx: &mut App) {
        self.visible.clear();
        self.panels[0].update(cx, |pane, cx| pane.set_scope(scope.clone(), cx));
        for panel in self.extra() { panel.update(cx, |pane, cx| pane.bind(scope.clone(), cx)); }
    }

    fn shown(&self, slot: usize) -> bool { self.visible.iter().any(|&(_, i)| i == slot) }

    pub(super) fn input(&self, enabled: bool, settings: bool, cx: &mut App) {
        for (i, panel) in self.panels.iter().enumerate() {
            let active = if settings { i == 0 } else { self.shown(i) };
            panel.update(cx, |pane, cx| pane.set_input_enabled(enabled && active, cx));
        }
    }

    pub(super) fn accepts(&self, request: &BusinessRequest, settings: bool, cx: &App) -> bool {
        self.panels.iter().enumerate().any(|(i, panel)| {
            (if settings || settings_read(request) { i == 0 } else { self.shown(i) })
                && panel.read(cx).can_dispatch(request)
        })
    }

    pub(super) fn receive(&self, slot: usize, response: &Response, cx: &mut App) {
        if self.panels[slot].update(cx, |pane, cx| pane.receive(response, cx))
            && let Ok(value) = &response.result {
            for (i, other) in self.panels.iter().enumerate() {
                if i != slot { other.update(cx, |pane, cx| pane.share_reply(&value["payload"], cx)); }
            }
        }
    }

    pub(super) fn rejected(&self, slot: usize, ticket: u64, cx: &mut App) {
        self.panels[slot].update(cx, |pane, cx| pane.rejected(ticket, cx));
    }

    pub(super) fn owner_closed(&self, epoch: u64, cx: &mut App) {
        for panel in &self.panels { panel.update(cx, |pane, cx| pane.owner_closed(epoch, cx)); }
    }
}

impl BusinessWorkbench {
    pub(super) fn listen_creation(panel: &Panel, slot: usize, cx: &mut Context<Self>) -> Subscription {
        cx.observe(panel, move |this, panel, cx| {
            let dock = &this.creation_dock;
            let Some(&(from, _)) = dock.visible.iter().find(|&&(_, i)| i == slot) else { return; };
            let to = panel.read(cx).route();
            if from == to || to == CreationPage::Settings { return; }
            if let Some(&(_, i)) = dock.visible.iter().find(|&&(page, _)| page == to) {
                // A link to a pane already on screen keeps both editors mounted.
                panel.update(cx, |source, cx| source.forward_link(from, &dock.panels[i], cx));
            }
            cx.emit(CreationLink { from, to });
        }).detach();
        cx.subscribe(panel, move |this, _, request: &BusinessRequest, cx| {
            this.pending.insert(request.ticket, (this.creation_scope.epoch, CREATION + slot));
            if this.accepts(request, cx) { cx.emit(request.clone()); }
            else { this.rejected(request.ticket, cx); }
        })
    }

    pub(crate) fn creation_panes(&self) -> Vec<(CreationPage, Panel)> {
        let dock = &self.creation_dock;
        dock.visible.iter().map(|&(page, i)| (page, dock.panels[i].clone())).collect()
    }

    pub(crate) fn set_creation_pages(&mut self, pages: &[CreationPage], cx: &mut Context<Self>) {
        let dock = &mut self.creation_dock;
        if dock.visible.len() == pages.len() && dock.visible.iter().all(|&(page, i)|
            pages.contains(&page) && dock.panels[i].read(cx).route() == page) { return; }

        // Reserve existing views before assigning free ones, even when the
        // incoming pane precedes the current one in the new split tree.
        let mut next = Vec::new();
        for &page in pages {
            let matches = |&i: &usize| dock.panels[i].read(cx).route() == page;
            if let Some(i) = dock.visible.iter().map(|&(_, i)| i).find(matches)
                .or_else(|| (0..dock.panels.len()).find(matches)) {
                next.push((page, i));
            }
        }
        for &page in pages {
            if next.iter().any(|&(p, _)| p == page) { continue; }
            let i = (0..dock.panels.len()).find(|&i| !next.iter().any(|&(_, slot)| slot == i))
                .unwrap_or_else(|| {
                    let i = dock.panels.len();
                    let pane = self.creation.read(cx).sibling(dock.tickets.clone());
                    let panel = cx.new(|_| pane);
                    self._subscriptions.push(Self::listen_creation(&panel, i, cx));
                    dock.panels.push(panel);
                    i
                });
            next.push((page, i));
        }
        // One project editor opens the project. On cold restore its first
        // registry read also populates the Home gallery in a neighbouring pane.
        let need_home = self.creation.read(cx).has_project() || next.len() == 1;
        let mut need_project = !next.iter().any(|&(page, i)| page != CreationPage::Home
            && dock.shown(i) && dock.panels[i].read(cx).route() == page);
        let old = std::mem::replace(&mut dock.visible, next);
        for &(page, i) in &dock.visible {
            let panel = &dock.panels[i];
            if old.iter().any(|&(_, slot)| slot == i) && panel.read(cx).route() == page { continue; }
            let refresh = if page == CreationPage::Home { need_home } else { std::mem::take(&mut need_project) };
            panel.update(cx, |pane, cx| pane.mount_page(page, refresh, cx));
        }
        self.sync_creation_input(cx);
    }

    pub(crate) fn creation_progress(&self, _value: &serde_json::Value, _cx: &mut App) {
        #[cfg(feature = "creation")]
        self.creation.read(_cx).activity.clone().measure(_value, _cx);
    }

    pub(crate) fn creation_changed(&self, id: &str, revision: u64, _job: &serde_json::Value, cx: &mut App) {
        #[cfg(feature = "creation")]
        if _job.is_object() { self.creation.read(cx).activity.clone().job_changed(id, revision, _job, cx); }
        // One open refreshes the project in every pane. Home reads the gallery separately.
        let mut refreshing = false;
        for (page, panel) in self.creation_panes() {
            if page != CreationPage::Home && refreshing { continue; }
            refreshing |= panel.update(cx, |pane, cx| pane.project_changed(id, revision, cx));
        }
    }
}
