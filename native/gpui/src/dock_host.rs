//! Window-local admission and displayed pose for tab docking. All coordinates are logical.
use std::{cell::RefCell, rc::Rc};
use gpui::{Bounds, Pixels, Point};
use pion_native_dev::{p7_dock::Dock, p7_display::Metadata};
use serde_json::{Value, json};
use crate::{topbar::TabId, workspace_dock::{Axis, CLOSE_ALONG, CLOSE_CROSS, Divider, DockLayout, Edge, Rect}};

#[cfg(test)]
use crate::workspace_dock::PROFILE_PANES;

#[derive(Clone, Default)]
pub(crate) struct DockHandle(Rc<RefCell<State>>);
struct State {
    layout: DockLayout,
    parked_creation: Option<DockLayout>,
    selected: TabId,
    home: bool,
    bounds: Option<Bounds<Pixels>>,
    enabled: bool,
    drag: Option<TabId>,
    hint: Option<(Rect, Edge)>,
    resize: Option<Resize>,
    pending: Option<DockLayout>,
    close_epoch: u64,
    profile: Option<Profile>,
}
#[derive(Default)]
struct Profile {
    dock: Dock,
    edit: Option<Value>,
    expected: Option<Value>,
    edited: bool,
    // Rendered divider path -> shared profile divider path. Valid until the
    // first grouped topology edit or a restored local override.
    paths: Vec<(u8, u8)>,
}
impl Profile {
    fn changed(&mut self) {
        self.edited = true;
        if self.expected.is_some() { self.edit = Some(self.dock.edit_json()); }
    }
}
struct Resize { divider: Divider, grab: f32, pose: DockLayout }
impl Default for State {
    fn default() -> Self { Self { layout: Default::default(), parked_creation: None, selected: TabId::Chat, home: false, bounds: None,
        enabled: false, drag: None, hint: None, resize: None, pending: None, close_epoch: 0, profile: None } }
}
impl State {
    fn area(&self) -> [f32;2] { self.bounds.map_or([0.;2], |b| [b.size.width.into(), b.size.height.into()]) }
    fn normalized(&self, p: Point<Pixels>) -> Option<[f32;2]> {
        let b = self.bounds?;
        let [w,h] = self.area();
        let xy = [(p.x-b.left()).as_f32()/w,(p.y-b.top()).as_f32()/h];
        xy.iter().all(|v| (0. ..1.).contains(v)).then_some(xy)
    }
    fn shown(&self) -> DockLayout {
        // Home borrows the Chat editor without altering the restored workspace tree.
        if self.home { return DockLayout::single(TabId::Chat); }
        if let Some(resize) = &self.resize { return resize.pose.clone(); }
        if self.layout.fits(self.area()) { self.layout.clone() } else { DockLayout::single(self.selected) }
    }
    fn reset(&mut self) { self.drag=None; self.hint=None; self.resize=None; }
    fn invalidate_close(&mut self) { self.close_epoch = self.close_epoch.wrapping_add(1); }
    fn install(&mut self, mut layout: DockLayout) {
        // Keep the window's current selection. Chat is the default on cold
        // start and the anchor for replay into an asynchronously loaded tree.
        if !layout.contains(self.selected) && self.selected.creation().is_none() { self.selected = TabId::Chat; }
        if self.profile.is_some() { layout.select_in_pane(self.selected, TabId::Chat); }
        else { layout.select(self.selected); }
        self.layout = layout;
        self.reset();
        self.invalidate_close();
    }
    fn has_tab(&self, tab: TabId) -> bool {
        self.layout.contains(tab) || self.profile.is_some() && tab.creation().is_some()
    }
    fn can_close(&self) -> bool {
        self.enabled && self.drag.is_none() && self.resize.is_none()
            && self.layout.fits(self.area())
    }
    fn commit(&mut self, next: DockLayout) -> bool {
        self.reset();
        if next==self.layout { return false; }
        self.invalidate_close();
        if let Some(profile) = &mut self.profile {
            profile.edited = true;
            profile.paths.clear();
        }
        self.parked_creation = None;
        self.pending=Some(next.clone()); self.layout=next; true
    }
    fn commit_resize(&mut self, path: u8, next: DockLayout) -> bool {
        // Without a shared write receipt, retain explicit resize edits through
        // the same local override as other grouped edits.
        if let Some(profile) = &mut self.profile
            && profile.expected.is_some()
            && let Some(&(_, retained)) = profile.paths.iter().find(|&&(visible, _)| visible == path) {
            // The old profile format can represent this ratio change without
            // learning about groups or changing any persisted visibility flags.
            let Some(divider) = next.dividers().into_iter().find(|d| d.path == path) else { return false; };
            if !profile.dock.resize(retained, f64::from(divider.ratio)) { return false; }
            profile.changed();
            self.layout = next;
            self.invalidate_close();
            true
        } else { self.commit(next) }
    }
    // Clicks and drops share the same measured body, excluding divider strips.
    fn pane_hit(&self, [x, y]: [f32; 2]) -> Option<(TabId, Rect)> {
        let area = self.area();
        self.layout.panels().into_iter()
            .map(|(tab, slot)| (tab, slot.inset_to_pane(area)))
            .find(|(_, r)| x >= r.x && x < r.x+r.w && y >= r.y && y < r.y+r.h)
    }
    fn target(&self, source: TabId, p: Point<Pixels>) -> Option<(DockLayout, Rect, Edge)> {
        let area = self.area();
        if !self.enabled || self.drag != Some(source) || !self.layout.fits(area) { return None; }
        let [x, y] = self.normalized(p)?;
        let (target, r) = self.pane_hit([x, y])?;
        let edge = Edge::at((x-r.x)/r.w, (y-r.y)/r.h);
        let next = self.layout.preview(source, target, edge, area)?;
        let slot = next.panels().into_iter().find(|(tab, _)| *tab == source)?.1;
        Some((next, slot.inset_to_pane(area), edge))
    }
    fn pointer_ratio(&self, d: Divider, p: Point<Pixels>) -> Option<f32> {
        let [x,y]=self.normalized(p)?;
        Some(match d.axis { Axis::X=>(x-d.rect.x)/d.rect.w, Axis::Y=>(y-d.rect.y)/d.rect.h })
    }
    fn resize_at(&self, p: Point<Pixels>) -> Option<DockLayout> {
        let r=self.resize.as_ref()?;
        let ratio=self.pointer_ratio(r.divider,p)?-r.grab;
        Some(self.layout.resized(r.divider.path,ratio,self.area()).unwrap_or_else(|| self.layout.clone()))
    }
}
impl DockHandle {
    pub(crate) fn startup(oneiron: bool) -> Self {
        let handle = Self::default();
        handle.set_home(oneiron);
        handle
    }
    pub(crate) fn home(&self) -> bool { self.0.borrow().home }
    // Use the retained layout so the sidebar width cannot make a compact
    // projection alternate between showing and hiding the rail.
    pub(crate) fn creation_only(&self) -> bool {
        self.0.borrow().layout.panels().iter().all(|(tab, _)| tab.creation().is_some())
    }
    pub(crate) fn set_home(&self, home: bool) {
        let mut s = self.0.borrow_mut();
        if s.home == home { return; }
        s.home = home;
        s.reset();
        s.invalidate_close();
    }
    pub(crate) fn use_profile(&self) {
        let mut s = self.0.borrow_mut();
        if s.profile.is_none() {
            s.layout = s.layout.clone().with_profile_tabs();
            s.profile = Some(Profile::default());
        }
    }
    pub(crate) fn profile(&self) -> bool { self.0.borrow().profile.is_some() }
    /// The project picker still queries this compatibility accessor; the shell always owns the rail.
    pub(crate) fn sidebar_chrome(&self) -> bool { true }
    /// Effective dock visibility, independent of focus and saved panel flags.
    /// The shell applies its own window/overlay gates before activating owners.
    pub(crate) fn pane_visible(&self, tab: TabId) -> bool { self.pane_rect(tab).is_some() }

    /// Raw workspace-normalized slot for a displayed tab, including seam
    /// reservations. Apply `Rect::inset_to_pane` with the measured area for
    /// the pane's outer bounds. Includes compact and live resize poses; drag
    /// hints have separate geometry. Projects always belong to shell chrome.
    pub(crate) fn pane_rect(&self, tab: TabId) -> Option<Rect> {
        self.projection().panels().into_iter().find_map(|(pane, rect)| (pane == tab).then_some(rect))
    }
    pub(crate) fn receive_profile(&self, value: &Value) -> bool {
        let Ok(metadata) = Metadata::parse(value) else { return false; };
        let mut s = self.0.borrow_mut();
        let Some(profile) = &mut s.profile else { return false; };
        // Startup adoption is read-only. A restored or explicitly edited local
        // tree wins. Early tab selection carries over without becoming an edit.
        if profile.edited || profile.expected.is_some() { return false; }
        if !metadata.ready { return true; }
        profile.dock.restore(metadata.layout.as_ref(), &metadata.visibility);
        let (layout, paths) = DockLayout::project(&profile.dock);
        profile.paths = paths;
        profile.expected = Some(json!({"layout":value["layout"], "visibility":value["visibility"]}));
        s.install(layout);
        true
    }
    fn profile_matches(&self, value: &Value) -> bool {
        Metadata::parse(value).is_ok() && self.0.borrow().profile.as_ref().and_then(|p| p.expected.as_ref())
            == Some(&json!({"layout":value["layout"], "visibility":value["visibility"]}))
    }
    pub(crate) fn take_profile_edit(&self) -> Option<Value> {
        let mut s = self.0.borrow_mut();
        let profile = s.profile.as_mut()?;
        let expected = profile.expected.clone()?;
        Some(json!({"expected":expected, "next":profile.edit.take()?}))
    }
    pub(crate) fn finish_profile_edit(&self, next: Option<Value>) {
        if let Some(profile) = &mut self.0.borrow_mut().profile {
            profile.expected = next;
            if profile.expected.is_none() { profile.edit = None; }
        }
    }
    pub(crate) fn restore(&self, layout: DockLayout) {
        let mut s=self.0.borrow_mut();
        s.pending = None;
        let layout = if let Some(profile) = &mut s.profile {
            profile.edited = true;
            profile.paths.clear();
            layout.with_profile_tabs()
        } else { layout };
        s.install(layout);
    }
    /// Until the optional module is ready, project only ordinary panes. Keep
    /// the saved split intact through startup and temporary disablement.
    pub(crate) fn set_creation_available(&self, available: bool) {
        let mut s = self.0.borrow_mut();
        if available {
            if let Some(layout) = s.parked_creation.take() { s.install(layout); }
        } else if s.layout.has_creation() {
            let layout = s.layout.clone();
            s.parked_creation = Some(layout.clone());
            if s.selected.creation().is_some() { s.selected = TabId::Chat; }
            s.install(layout.without_creation());
        }
    }
    /// Click, keyboard cycle, and sidebar navigation change the displayed pose.
    /// Selection never queues a layout write or modifies profile visibility.
    pub(crate) fn select(&self, tab: TabId) {
        let mut s=self.0.borrow_mut();
        if !s.has_tab(tab) { return; }
        let focused = s.selected;
        s.reset(); s.invalidate_close();
        if s.profile.is_some() { s.layout.select_in_pane(tab, focused); }
        else { s.layout.select(tab); }
        s.selected = tab;
    }
    pub(crate) fn measure(&self, bounds: Bounds<Pixels>) -> bool {
        let mut s=self.0.borrow_mut();
        if s.bounds==Some(bounds) { return false; }
        s.reset(); s.invalidate_close(); s.bounds=Some(bounds); true
    }
    pub(crate) fn enabled(&self, enabled: bool) {
        let mut s=self.0.borrow_mut();
        let enabled = enabled && !s.home;
        if !enabled && s.enabled {
            s.reset();
            s.invalidate_close();
        }
        s.enabled=enabled;
    }
    pub(crate) fn split_pane_at(&self, position: Point<Pixels>) -> Option<TabId> {
        let s = self.0.borrow();
        if !s.enabled || s.home || !s.layout.is_split() || !s.layout.fits(s.area()) { return None; }
        s.pane_hit(s.normalized(position)?).map(|(tab, _)| tab)
    }
    /// Arm the drag source at press. The topbar owns the original hold and
    /// movement thresholds; call `hover`/`drop_at` only for a qualified drag.
    pub(crate) fn begin(&self, tab: TabId) {
        let mut s = self.0.borrow_mut();
        s.reset();
        if s.enabled && s.bounds.is_some() && s.has_tab(tab) { s.drag = Some(tab); }
    }
    pub(crate) fn cancel(&self) { let mut s=self.0.borrow_mut(); s.drag=None; s.hint=None; }
    pub(crate) fn clear_hover(&self) { self.0.borrow_mut().hint=None; }
    pub(crate) fn hover(&self, tab: TabId, at: Point<Pixels>) -> bool {
        let mut s=self.0.borrow_mut(); s.hint=s.target(tab,at).map(|(_,rect,edge)| (rect,edge)); s.hint.is_some()
    }
    /// Re-hit-test live geometry on release; an accepted drop selects its
    /// source and queues one layout snapshot for the window's existing store.
    pub(crate) fn drop_at(&self, tab: TabId, at: Point<Pixels>) -> bool {
        let mut s=self.0.borrow_mut();
        let next=s.target(tab,at); s.reset();
        if let Some((next,_,_))=next { s.selected=tab; s.commit(next) } else { false }
    }
    /// The dragged tab's inset panel in the proposed pose, in normalized units.
    pub(crate) fn hint(&self)->Option<(Rect,Edge)> { self.0.borrow().hint }
    /// Paint snapshot: use one projection for slots, seams, and their close
    /// targets. Hidden tabs have no slot. Shell geometry is independent.
    pub(crate) fn projection(&self)->DockLayout { self.0.borrow().shown() }
    pub(crate) fn resizing(&self)->bool { self.0.borrow().resize.is_some() }
    pub(crate) fn cancel_resize(&self)->bool { self.0.borrow_mut().resize.take().is_some() }
    pub(crate) fn begin_resize(&self, path:u8, at:Point<Pixels>) -> bool {
        let mut s=self.0.borrow_mut();
        if !s.can_close() { return false; }
        let shown = s.shown();
        let Some(d)=shown.dividers().into_iter().find(|d| d.path==path) else { return false; };
        let Some([x,y])=s.normalized(at) else { return false; };
        if !(d.rect.x..=d.rect.x+d.rect.w).contains(&x) || !(d.rect.y..=d.rect.y+d.rect.h).contains(&y) { return false; }
        let area = s.area();
        let inner = d.rect.inset_to_pane(area);
        let (along, start, length, long_size, span) = match d.axis {
            Axis::X => (y, inner.y, inner.h, area[1], d.rect.w * area[0]),
            Axis::Y => (x, inner.x, inner.w, area[0], d.rect.h * area[1]),
        };
        let grab=s.pointer_ratio(d,at).unwrap()-d.ratio;
        // Match the visible strip, with one logical pixel for layout rounding.
        const HIT_SLOP: f32 = 1.;
        let slop = HIT_SLOP / long_size;
        let half = d.axis.strip_width() * 0.5;
        if !(start - slop..=start + length + slop).contains(&along)
            || grab.abs()*span > half + HIT_SLOP { return false; }
        let from_mid = (along - (start + length * 0.5)) * long_size;
        let cross = grab * span + half;
        let offset = d.axis.close_cross_offset();
        if (offset..offset + CLOSE_CROSS).contains(&cross)
            && shown.close_targets(path).into_iter().flatten().any(|target| {
                let start = target.along - CLOSE_ALONG * 0.5;
                (start..start + CLOSE_ALONG).contains(&from_mid)
            }) {
            return false;
        }
        s.invalidate_close();
        s.resize=Some(Resize{divider:d,grab,pose:s.layout.clone()}); true
    }
    pub(crate) fn move_resize(&self, at:Point<Pixels>) -> bool {
        let mut s=self.0.borrow_mut(); let Some(next)=s.resize_at(at) else { return s.resize.take().is_some(); };
        let r=s.resize.as_mut().unwrap(); if next==r.pose { return false; } r.pose=next; true
    }
    pub(crate) fn finish_resize(&self, at:Point<Pixels>) -> bool {
        let mut s=self.0.borrow_mut(); let Some(resize) = &s.resize else { return false; };
        let path = resize.divider.path;
        let next=s.resize_at(at); s.resize=None; next.is_some_and(|n| n != s.layout && s.commit_resize(path, n))
    }
    pub(crate) fn step(&self,path:u8,key:&str)->bool {
        let mut s=self.0.borrow_mut(); if !s.can_close() { return false; }
        let Some(d)=s.shown().dividers().into_iter().find(|d| d.path==path) else { return false; };
        let delta=match (d.axis,key) { (Axis::X,"left")|(Axis::Y,"up")=>-0.04,(Axis::X,"right")|(Axis::Y,"down")=>0.04,_=>return false };
        let next=s.layout.resized(path,d.ratio+delta,s.area()); next.is_some_and(|n| s.commit_resize(path, n))
    }
    pub(crate) fn split_selected(&self,edge:Edge)->bool {
        let mut s=self.0.borrow_mut(); if !s.can_close() { return false; }
        let t=s.selected;
        let next=s.layout.preview(t,t,edge,s.area()).or_else(|| s.layout.panels().into_iter().filter(|(other,_)| *other!=t)
            .find_map(|(other,_)| s.layout.preview(t,other,edge,s.area())));
        next.is_some_and(|n| s.commit(n))
    }
    /// Capture at press; use `admits_close` to validate that witness on activation.
    pub(crate) fn close_epoch(&self) -> u64 { self.0.borrow().close_epoch }

    pub(crate) fn admits_close(&self, path: u8, tab: TabId, epoch: u64) -> bool {
        let s = self.0.borrow();
        epoch == s.close_epoch && s.can_close() && s.layout.close_target(path, tab).is_some()
    }

    /// Recheck live eligibility and return the tab to keep selected in the topbar.
    pub(crate) fn close_pane(&self, path: u8, tab: TabId) -> Option<TabId> {
        let mut s = self.0.borrow_mut();
        if !s.can_close() { return None; }
        let (next, neighbour) = s.layout.close_pane(path, tab)?;
        let selected = if next.panels().iter().any(|(active, _)| *active == s.selected) {
            s.selected
        } else {
            neighbour
        };
        s.commit(next);
        s.selected = selected;
        Some(selected)
    }
    /// Drain explicit grouped layout edits. Restore and selection never enqueue.
    pub(crate) fn take_commit(&self)->Option<DockLayout> { self.0.borrow_mut().pending.take() }
    /// The Chat entity and its glass/lights belong to its own visible pane,
    /// even when another pane's topbar tab currently holds keyboard focus.
    pub(crate) fn chat_context(&self) -> (&'static str, Option<f32>) {
        let s=self.0.borrow(); let panels=s.shown().panels();
        match panels.iter().find(|(t,_)| *t==TabId::Chat) {
            Some((_, r)) => (TabId::Chat.title(), (panels.len() > 1).then(|| {
                let [top, bottom] = r.seam_insets()[1];
                (s.area()[1] * r.h - top - bottom).max(0.)
            })),
            None=>(s.selected.title(),None),
        }
    }
}

#[derive(Default)]
pub(crate) struct LayoutPort {
    dock: Option<DockHandle>,
    attempted: bool,
    refresh: bool,
    flight: Option<(u64, Method, Option<Value>)>,
}
use pion_native_dev::{agent_wire::{AgentMethod as Method, AgentMode}, read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner}};
impl LayoutPort {
    pub fn bind(&mut self, dock: DockHandle) { self.dock = Some(dock); }
    pub fn pump(&mut self, owner: &mut ReadOnlyOwner, tickets: &std::cell::Cell<u64>) {
        let Some(dock) = &self.dock else { return; };
        if self.flight.is_some() || owner.state() != OwnerState::Ready { return; }
        let method;
        let mut next = None;
        let params = if !self.attempted || self.refresh {
            self.attempted = true;
            method = Method::DisplayRead;
            json!({})
        } else if owner.mode() == AgentMode::Interactive {
            let Some(params) = dock.take_profile_edit() else { return; };
            method = Method::DisplayLayoutSet;
            next = Some(params["next"].clone());
            params
        } else { return; };
        let Some(ticket) = tickets.get().checked_add(1) else { return; };
        tickets.set(ticket);
        if owner.request(method, params, ticket).is_ok() { self.flight = Some((ticket, method, next)); }
        else { dock.finish_profile_edit(None); self.refresh = false; }
    }
    pub fn event(&mut self, owner: &ReadOnlyOwner, event: &OwnerEvent) -> bool {
        let Some((ticket, method, _)) = &self.flight else { return false; };
        let value = match event {
            OwnerEvent::Response(r) if r.ticket == *ticket && r.method == *method && r.connection_epoch == owner.connection_epoch() => r.result.as_ref().ok(),
            OwnerEvent::Rejected { ticket: rejected } if rejected == ticket => None,
            _ => return false,
        };
        let (_, _, next) = self.flight.take().unwrap();
        let dock = self.dock.as_ref().unwrap();
        if let Some(next) = next {
            let mut receipt = next.clone();
            receipt["version"] = json!(1);
            if value == Some(&receipt) {
                dock.finish_profile_edit(Some(next));
                self.refresh = true;
            } else { dock.finish_profile_edit(None); }
        } else if self.refresh {
            self.refresh = false;
            if !value.is_some_and(|value| dock.profile_matches(value)) { dock.finish_profile_edit(None); }
        } else {
            if !value.is_some_and(|value| dock.receive_profile(value)) || owner.mode() != AgentMode::Interactive {
                dock.finish_profile_edit(None);
            }
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{bounds,point,px,size};
    fn measured(width:f32)->Bounds<Pixels> { bounds(point(px(416.),px(91.)),size(px(width),px(800.))) }
    #[test]
    fn profile_layout_cas_roundtrips_wire_ratio() {
        use pion_native_dev::agent_wire::{FrameDecoder, Incoming, Session, parse_json};

        fn unframe(frame: &[u8]) -> Vec<u8> {
            let mut decoder = FrameDecoder::default();
            let [payload] = decoder.push(frame).unwrap().try_into().unwrap();
            decoder.finish().unwrap();
            payload
        }

        let mut session = Session::new_interactive(1).unwrap();
        let hello = session.hello().unwrap();
        session.receive(&unframe(&hello)).unwrap();
        session.receive(br#"{"kind":"desktop-selected","major":1,"minor":0,"families":["agent","control"]}"#).unwrap();
        session.accept().unwrap();
        session.receive(br#"{"kind":"ready","agentEnabled":true}"#).unwrap();
        let (id, _) = session.request(Method::DisplayRead, json!({}), 1).unwrap();
        assert_eq!(id, 1);
        // Feed host JSON verbatim so both sides of the assertion do not share the wire parser.
        let raw = br#"{"kind":"response","id":1,"ok":true,"value":{
            "version":1,"state":"ready","themeId":null,"preferences":{},
            "preserved":{"favorites":0,"sort":0,"reading":0,"unsupported":[]},
            "visibility":{"projects":true,"chat":true,"review":false,"terminal":true,"gitCommitTree":false},
            "layout":{"version":3,"root":{"type":"split","axis":"x","ratio":0.09007222205400467,
                "first":{"type":"panel","panel":"projects"},
                "second":{"type":"split","axis":"x","ratio":0.68,
                    "first":{"type":"split","axis":"y","ratio":0.7,
                        "first":{"type":"split","axis":"y","ratio":0.6,
                            "first":{"type":"panel","panel":"chat"},
                            "second":{"type":"panel","panel":"gitCommitTree"}},
                        "second":{"type":"panel","panel":"terminal"}},
                    "second":{"type":"panel","panel":"review"}}}}
        }}"#;
        let mut frame = (raw.len() as u32).to_be_bytes().to_vec();
        frame.extend_from_slice(raw);
        let Incoming::Response(read) = session.receive(&unframe(&frame)).unwrap() else { panic!("expected display.read response") };

        let dock = DockHandle::default();
        dock.use_profile();
        dock.enabled(true);
        dock.measure(measured(1800.));
        dock.select(TabId::Terminal);
        assert!(dock.pane_visible(TabId::Terminal));
        assert!(dock.projection().dividers().is_empty());
        assert!(dock.receive_profile(&read.result.unwrap()));
        assert_eq!(dock.0.borrow().selected, TabId::Terminal);
        assert!(dock.pane_visible(TabId::Terminal));
        assert_eq!(dock.projection().dividers().len(), 1);
        assert!(dock.take_commit().is_none());
        assert!(dock.take_profile_edit().is_none());
        assert!(dock.step(1, "down"));
        let (id, frame) = session.request(Method::DisplayLayoutSet, dock.take_profile_edit().unwrap(), 2).unwrap();
        let mut expected = Dock::default().edit_json();
        expected["layout"]["root"]["ratio"] = json!(0.09007222205400467_f64);
        expected["visibility"]["terminal"] = json!(true);
        let mut next = expected.clone();
        next["layout"]["root"]["second"]["first"]["ratio"] = json!(f64::from(0.7_f32 + 0.04_f32));
        assert_eq!(parse_json(&unframe(&frame)).unwrap(), json!({
            "kind":"request", "id":id, "method":"display.layout.set", "params":{"expected":expected,"next":next}
        }));
    }

    #[test]
    fn startup_home_survives_split_restore_without_overwriting_the_workspace() {
        use TabId::{Chat, Terminal};
        assert!(!DockHandle::startup(false).home());
        let handle = DockHandle::startup(true);
        assert!(handle.home());
        handle.use_profile();
        handle.measure(measured(1800.));
        let mut profile = Dock::default();
        profile.set("terminal", true);
        assert!(handle.receive_profile(&ready(&profile)));
        assert_eq!(handle.projection().panels(), DockLayout::single(Chat).panels());
        assert!(!handle.pane_visible(Terminal));
        handle.set_home(false);
        assert!(handle.pane_visible(Chat) && handle.pane_visible(Terminal));
        let split = handle.projection();
        let reopened = DockHandle::startup(true);
        reopened.use_profile();
        reopened.measure(measured(1800.));
        reopened.restore(split.clone());
        assert!(reopened.home() && reopened.projection().dividers().is_empty());
        reopened.set_home(false);
        assert_eq!(reopened.projection(), split);
        assert!(reopened.take_commit().is_none() && handle.take_profile_edit().is_none());
    }

    #[test]
    fn profile_selection_follows_the_visible_pane_and_replaces_only_the_active_pane() {
        use TabId::{Chat, GitTree, Memory, Projects, Review, Terminal};
        let handle = DockHandle::default();
        handle.use_profile();
        handle.enabled(true);
        handle.measure(measured(1800.));
        // Imported Projects stay outside the dock even when saved elsewhere.
        let mut profile = Dock::default();
        assert!(profile.exchange("projects", "chat"));
        profile.set("terminal", true);
        let value = ready(&profile);
        assert!(handle.receive_profile(&value));
        assert!(handle.sidebar_chrome());
        assert!(!handle.pane_visible(Projects));
        let chat_slot = handle.pane_rect(Chat).unwrap();
        let terminal_slot = handle.pane_rect(Terminal).unwrap();
        let dividers = handle.projection().dividers();

        handle.select(Terminal);
        assert_eq!(handle.pane_rect(Terminal), Some(terminal_slot));
        assert_eq!(handle.pane_rect(Chat), Some(chat_slot));
        handle.select(Memory);
        assert_eq!(handle.pane_rect(Memory), Some(terminal_slot));
        assert_eq!(handle.pane_rect(Chat), Some(chat_slot));
        assert!(!handle.pane_visible(Terminal));
        handle.select(Chat);
        handle.select(Review);
        assert_eq!(handle.pane_rect(Review), Some(chat_slot));
        assert_eq!(handle.pane_rect(Memory), Some(terminal_slot));
        handle.select(GitTree);
        assert_eq!(handle.pane_rect(GitTree), Some(chat_slot));
        assert_eq!(handle.projection().dividers(), dividers);

        handle.measure(measured(220.));
        assert_eq!(handle.projection().panels(), DockLayout::single(GitTree).panels());
        assert!(!handle.pane_visible(Memory));
        handle.measure(measured(1800.));
        assert_eq!(handle.pane_rect(Memory), Some(terminal_slot));
        assert_eq!(handle.0.borrow().profile.as_ref().unwrap().dock, profile);
        assert!(handle.take_commit().is_none());
        assert!(handle.take_profile_edit().is_none());
    }

    fn ready(dock: &Dock) -> Value {
        let mut value = dock.edit_json();
        value["version"] = json!(1);
        value["state"] = json!("ready");
        value["themeId"] = Value::Null;
        value["preferences"] = json!({});
        value["preserved"] = json!({"favorites":0,"sort":0,"reading":0,"unsupported":[]});
        value
    }

    #[test]
    fn profile_drag_splits_then_swaps_and_preserves_the_shared_profile() {
        use TabId::{Chat, Terminal};
        let handle = DockHandle::default();
        handle.use_profile();
        handle.enabled(true);
        handle.measure(measured(1000.));
        let profile = Dock::default();
        assert!(handle.receive_profile(&ready(&profile)));
        handle.begin(Terminal);
        let right = point(px(1330.), px(491.));
        assert!(handle.hover(Terminal, right));
        assert!(!handle.pane_visible(Terminal));
        assert!(handle.take_commit().is_none());
        assert!(handle.drop_at(Terminal, right));
        let split = handle.take_commit().unwrap();
        assert_eq!(split.dividers().len(), 1);
        assert!(!handle.hover(Terminal, right));
        let left_slot = handle.pane_rect(Chat).unwrap();
        let right_slot = handle.pane_rect(Terminal).unwrap();
        handle.begin(Terminal);
        let center_left = point(px(662.), px(491.));
        assert!(handle.drop_at(Terminal, center_left));
        assert_eq!(handle.pane_rect(Terminal), Some(left_slot));
        assert_eq!(handle.pane_rect(Chat), Some(right_slot));
        let committed = handle.take_commit().unwrap();
        let restored = DockHandle::default();
        restored.use_profile();
        restored.measure(measured(1000.));
        restored.restore(DockLayout::from_json(&committed.to_json(None)).unwrap());
        assert!(!restored.receive_profile(&ready(&profile)));
        assert_eq!(restored.projection(), handle.projection());
        assert!(restored.take_commit().is_none());
        assert!(handle.take_profile_edit().is_none());
        assert_eq!(handle.0.borrow().profile.as_ref().unwrap().dock, profile);
    }

    #[test]
    fn tool_selection_works_before_profile_resolution_without_seeding_a_write() {
        let handle = DockHandle::default();
        handle.use_profile();
        handle.measure(measured(1800.));
        for tab in PROFILE_PANES {
            handle.select(tab);
            assert!(handle.pane_visible(tab));
            assert!(handle.projection().dividers().is_empty());
            assert!(handle.take_profile_edit().is_none());
            handle.select(TabId::Chat);
            assert!(handle.pane_visible(TabId::Chat));
            assert!(!handle.pane_visible(tab));
        }
        let mut saved = Dock::default();
        saved.set("terminal", true);
        let (imported, _) = DockLayout::project(&saved);
        handle.select(TabId::Review);
        assert!(handle.receive_profile(&ready(&saved)));
        assert_eq!(handle.pane_rect(TabId::Review), Some(imported.panels()[0].1));
        assert_eq!(handle.pane_rect(TabId::Terminal), Some(imported.panels()[1].1));
        assert_eq!(handle.projection().dividers(), imported.dividers());
        assert!(handle.take_profile_edit().is_none());
        assert!(handle.take_commit().is_none());
    }

    #[test]
    fn sidebar_chat_selection_restores_its_slot_after_tool_focus_and_restart() {
        use TabId::{Chat, Review, Terminal};
        let handle = DockHandle::default();
        handle.use_profile();
        handle.enabled(true);
        handle.measure(measured(1000.));
        handle.begin(Terminal);
        assert!(handle.drop_at(Terminal, point(px(1330.), px(491.))));
        assert!(handle.step(1, "left"));
        let saved = handle.take_commit().unwrap();
        let slots = saved.panels();

        // Switch the left pane to Review, focus the visible Terminal, then
        // follow the sidebar path (Select Chat) for another session.
        handle.select(Chat);
        handle.select(Review);
        assert!(!handle.pane_visible(Chat));
        handle.select(Terminal);
        handle.select(Chat);
        assert_eq!(handle.projection().panels(), slots);
        assert_eq!(handle.projection().dividers(), saved.dividers());
        assert!(handle.take_commit().is_none());

        let restarted = DockHandle::default();
        restarted.use_profile();
        restarted.measure(measured(1000.));
        restarted.restore(DockLayout::from_json(&saved.to_json(None)).unwrap());
        assert!(!restarted.receive_profile(&ready(&Dock::default())));
        assert_eq!(restarted.projection().panels(), slots);
        assert_eq!(restarted.projection().dividers(), saved.dividers());
        assert!(restarted.take_commit().is_none());
        assert!(restarted.take_profile_edit().is_none());
    }

    #[test]
    fn creation_children_swap_and_restore_when_the_module_is_ready() {
        use crate::creation::CreationPage::{Assets, Video};
        use TabId::{Chat, Creation};
        let handle = DockHandle::default();
        handle.use_profile();
        handle.enabled(true);
        handle.measure(measured(1280.));
        let right = point(px(1650.), px(482.));
        let bottom = point(px(1440.), px(854.));
        handle.begin(Creation(Assets));
        assert!(handle.drop_at(Creation(Assets), right));
        handle.begin(Creation(Video));
        assert!(handle.drop_at(Creation(Video), bottom));
        handle.begin(Creation(Assets));
        assert!(handle.drop_at(Creation(Assets), point(px(1400.), px(701.))));
        let saved = handle.take_commit().unwrap();
        assert_eq!(saved.panels().iter().map(|p| p.0).collect::<Vec<_>>(), [Chat, Creation(Video), Creation(Assets)]);
        let restored = DockHandle::default();
        restored.use_profile();
        restored.measure(measured(1280.));
        restored.restore(DockLayout::from_json(&saved.to_json(None)).unwrap());
        restored.set_creation_available(false);
        assert_eq!(restored.projection().panels(), DockLayout::default().panels());
        restored.set_creation_available(true);
        assert_eq!(restored.projection(), saved);
        assert!(restored.take_commit().is_none());
    }

    #[test]
    fn local_restore_replays_a_selection_without_replacing_saved_geometry() {
        use TabId::{Chat, Review, Terminal};
        let handle = DockHandle::default();
        handle.use_profile();
        handle.measure(measured(1000.));
        handle.select(Review);
        let saved = DockLayout::default().with_profile_tabs().preview(Terminal, Chat, Edge::Right, [1000., 800.]).unwrap();
        handle.restore(saved.clone());
        assert_eq!(handle.pane_rect(Review), Some(saved.panels()[0].1));
        assert_eq!(handle.pane_rect(Terminal), Some(saved.panels()[1].1));
        assert_eq!(handle.projection().dividers(), saved.dividers());
        assert!(!handle.receive_profile(&ready(&Dock::default())));
        assert!(handle.take_commit().is_none());
    }

    #[test]
    fn profile_resize_targets_retained_path_after_hidden_branches_fold() {
        let handle = DockHandle::default();
        handle.use_profile();
        handle.measure(measured(1800.));
        handle.enabled(true);
        let mut dock = Dock::default();
        dock.set("projects", false);
        dock.set("terminal", true);
        assert!(handle.receive_profile(&ready(&dock)));
        assert!(handle.take_profile_edit().is_none());
        assert!(handle.step(1, "down"));
        let edit = handle.take_profile_edit().unwrap();
        let root = &edit["next"]["layout"]["root"];
        assert_eq!(root["ratio"], 0.2);
        assert!((root["second"]["first"]["ratio"].as_f64().unwrap() - 0.74).abs() < 0.00001);
        assert_eq!(root["second"]["first"]["first"]["ratio"], 0.6);
        assert_eq!(edit["next"]["visibility"]["gitCommitTree"], false);
        assert!(handle.pane_visible(TabId::Chat));

        // Shared CAS is unavailable after loss of the expected snapshot.
        handle.finish_profile_edit(None);
        assert!(handle.step(1, "down"));
        assert_eq!(handle.take_commit(), Some(handle.projection()));
        assert!(handle.take_profile_edit().is_none());
    }
    #[test]
    fn preview_uses_real_workspace_origin_and_release_revalidates() {
        let d=DockHandle::default(); d.measure(measured(1000.)); d.enabled(true);
        let at=point(px(1330.),px(455.)); d.begin(TabId::Memory);
        assert!(d.hover(TabId::Memory,at));
        assert!((d.hint().unwrap().0.x - 0.508).abs() < 0.00001);
        assert_eq!(d.projection().panels().len(), 1); assert!(d.take_commit().is_none());
        d.measure(measured(1050.)); assert!(!d.drop_at(TabId::Memory,at));
        d.begin(TabId::Memory); assert!(d.drop_at(TabId::Memory,at)); assert_eq!(d.projection().panels().len(), 2);
        assert!(d.take_commit().is_some()); assert!(d.take_commit().is_none());
        assert_eq!(d.chat_context(),("对话",Some(800.)));
        assert!(!d.begin_resize(1,point(px(951.),px(450.))));
        assert!(d.begin_resize(1,point(px(949.5),px(450.))));
        d.cancel_resize();
        let handle=point(px(941.),px(450.)); assert!(d.begin_resize(1,handle));
        let next=point(px(838.),px(450.)); assert!(d.move_resize(next)); assert!(d.take_commit().is_none());
        d.cancel_resize(); assert_eq!(d.projection().dividers()[0].ratio,0.5);
        assert!(d.begin_resize(1,handle)); assert!(d.finish_resize(next)); assert!(d.take_commit().is_some());
        d.measure(measured(290.)); assert_eq!(d.projection().panels().len(), 1); assert_eq!(d.chat_context(),("记忆",None));
        d.select(TabId::Chat); assert_eq!(d.chat_context(),("对话",None));
        assert_eq!(d.close_pane(1, TabId::Chat), None);
        assert!(d.take_commit().is_none());
        d.measure(measured(1050.));
        assert_eq!(d.projection().panels().len(), 2);
    }

    #[test]
    fn drop_excludes_the_seam_and_nested_divider_stops_at_it() {
        use TabId::{Chat, Memory, Status};
        let d = DockHandle::default();
        let area = [1200., 800.];
        let two = DockLayout::default().preview(Memory, Chat, Edge::Right, area).unwrap();
        d.measure(measured(area[0]));
        d.restore(two.clone());
        d.enabled(true);
        d.begin(Status);
        // Relative to the raw slot Left wins; relative to the inset pane Top wins.
        let just_inside = point(px(570.2), px(297.));
        assert!(d.hover(Status, just_inside));
        assert_eq!(d.hint().unwrap().1, Edge::Top);
        for x in [1009., 1016., 1023.] {
            assert!(!d.hover(Status, point(px(x), px(291.))));
        }
        assert!(d.hint().is_none());
        assert!(!d.drop_at(Status, point(px(1016.), px(291.))));
        assert!(d.take_commit().is_none());

        let three = two.preview(Status, Chat, Edge::Bottom, area).unwrap();
        d.restore(three);
        assert_eq!(d.chat_context(), (Chat.title(), Some(400. - 7.)));
        assert!(!d.begin_resize(2, point(px(1010.), px(491.))));
        assert!(!d.begin_resize(2, point(px(700.), px(500.))));
        assert!(d.begin_resize(2, point(px(1008.5), px(498.5))));
    }

    #[test]
    fn stacked_close_targets_leave_the_center_gap_and_rim_for_resize() {
        let d = DockHandle::default();
        let area = [1200., 800.];
        let two = DockLayout::default().preview(TabId::Memory, TabId::Chat, Edge::Right, area).unwrap();
        d.measure(measured(area[0]));
        d.enabled(true);
        d.restore(two.clone());
        assert!(!d.begin_resize(1, point(px(1016.), px(477.))));
        assert!(!d.begin_resize(1, point(px(1016.), px(505.))));
        assert!(d.begin_resize(1, point(px(1016.), px(491.))));
        d.cancel_resize();
        assert!(d.begin_resize(1, point(px(1008.5), px(477.))));
        d.cancel_resize();
        assert!(d.begin_resize(1, point(px(1016.), px(871.))));
        d.restore(two.preview(TabId::Status, TabId::Chat, Edge::Bottom, area).unwrap());
        assert!(!d.begin_resize(1, point(px(1016.), px(491.)))); // Lone button centers.
        assert!(d.begin_resize(1, point(px(1016.), px(477.))));
        d.cancel_resize();
        // The visible horizontal midpoint is x=712, four pixels short of the raw midpoint.
        assert!(!d.begin_resize(2, point(px(687.), px(491.))));
        assert!(!d.begin_resize(2, point(px(726.), px(491.))));
        assert!(d.begin_resize(2, point(px(712.), px(491.))));
        d.cancel_resize();
        assert!(d.begin_resize(2, point(px(739.), px(491.))));
    }

    #[test]
    fn close_press_witness_expires_across_pose_and_admission_changes() {
        use TabId::{Chat, Memory, Status};
        let d = DockHandle::default();
        let two = DockLayout::default().preview(Memory, Chat, Edge::Right, [1000., 800.]).unwrap();
        d.restore(two.clone());
        d.measure(measured(1000.));
        d.enabled(true);
        let epoch = d.close_epoch();
        assert!(d.admits_close(1, Memory, epoch));
        assert!(!d.admits_close(1, Status, epoch));
        assert!(!d.measure(measured(1000.)));
        assert_eq!(d.close_epoch(), epoch);

        d.measure(measured(1050.));
        assert!(!d.admits_close(1, Memory, epoch));
        let epoch = d.close_epoch();
        d.select(Chat);
        assert!(!d.admits_close(1, Memory, epoch));
        let epoch = d.close_epoch();
        d.enabled(false);
        let disabled = d.close_epoch();
        d.enabled(false);
        assert_eq!(d.close_epoch(), disabled);
        d.enabled(true);
        assert!(!d.admits_close(1, Memory, epoch));
        let epoch = d.close_epoch();
        d.restore(two);
        assert!(!d.admits_close(1, Memory, epoch));
        let epoch = d.close_epoch();
        assert!(d.begin_resize(1, point(px(941.), px(450.))));
        assert!(!d.admits_close(1, Memory, d.close_epoch()));
        assert!(d.cancel_resize());
        assert!(!d.admits_close(1, Memory, epoch));
        let epoch = d.close_epoch();
        assert!(d.step(1, "left"));
        assert!(!d.admits_close(1, Memory, epoch));
        assert!(d.admits_close(1, Memory, d.close_epoch()));
        assert_eq!(d.close_pane(1, Memory), Some(Chat));
        assert!(!d.admits_close(1, Chat, d.close_epoch()));
    }

    #[test]
    fn close_revalidates_and_commits_once_without_deleting_tabs() {
        use TabId::{Chat, Memory, Status};
        let d = DockHandle::default();
        d.measure(measured(1000.));
        d.restore(DockLayout::default().preview(Memory, Chat, Edge::Right, [1000., 800.]).unwrap());
        let before = d.projection();
        assert_eq!(d.close_pane(1, Memory), None);
        d.enabled(true);
        assert_eq!(d.close_pane(1, Status), None);
        d.begin(Memory);
        assert_eq!(d.close_pane(1, Memory), None);
        d.cancel();
        assert!(d.begin_resize(1,point(px(916.),px(450.))));
        assert_eq!(d.close_pane(1, Memory), None);
        assert!(d.cancel_resize());
        assert_eq!(d.projection(), before);
        assert!(d.take_commit().is_none());

        // Closing a different pane keeps the current tab selected.
        assert_eq!(d.close_pane(1, Memory), Some(Chat));
        let confirmed = d.projection();
        assert_eq!(d.close_pane(1, Chat), None);
        assert_eq!(d.take_commit(), Some(confirmed));
        assert!(d.take_commit().is_none());
        d.select(Memory);
        assert_eq!(d.projection().panels()[0].0, Memory);
        assert!(d.take_commit().is_none());
    }

    #[test]
    fn middle_pane_closes_toward_the_pressed_divider() {
        use TabId::{Chat, Memory, Status};
        let area = [1200., 800.];
        let three = DockLayout::default().preview(Memory, Chat, Edge::Right, area).unwrap()
            .preview(Status, Chat, Edge::Right, area).unwrap();
        let d = DockHandle::default();
        d.measure(measured(area[0]));
        d.enabled(true);
        for (path, neighbour, ratio) in [(1, Memory, 0.25), (2, Chat, 0.5)] {
            d.restore(three.clone());
            d.select(Status);
            let epoch = d.close_epoch();
            assert!(d.admits_close(1, Status, epoch) && d.admits_close(2, Status, epoch));
            assert!(!d.admits_close(1, Chat, epoch));
            assert!(!d.begin_resize(1, point(px(1016.), px(477.))));
            assert_eq!(d.close_pane(path, Status), Some(neighbour));
            assert!(!d.admits_close(path, Status, epoch));
            assert_eq!(d.take_commit().unwrap().dividers()[0].ratio, ratio);
            assert!(d.take_commit().is_none());
        }
    }

    #[test]
    fn close_selected_pane_focuses_its_neighbour() {
        use TabId::{Chat, Memory, Status};
        let area = [1000., 800.];
        let two = DockLayout::default().preview(Memory, Chat, Edge::Right, area).unwrap();
        let three = two.preview(Status, Chat, Edge::Bottom, area).unwrap();
        let d = DockHandle::default();
        d.measure(measured(area[0]));
        d.restore(three);
        d.enabled(true);
        d.select(Status);
        assert_eq!(d.close_pane(2, Status), Some(Chat));
        assert_eq!(d.take_commit(), Some(two));
        assert!(d.take_commit().is_none());
        d.select(Status);
        assert_eq!(d.projection().panels()[0].0, Status);
        assert_eq!(d.projection().panels()[1].0, Memory);
    }
}
