//! Private, single-use in-process drag receipts. No serialized data is trusted.
use super::*;
use gpui::{App, Bounds, Pixels, Point};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Landing { Before(Item), After(Item), Into(Option<String>) }
#[derive(Clone)]
pub(super) struct SessionDrag {
    owner: Rc<()>,
    scope: BusinessScope,
    revision: u64,
    members: Rc<Value>,
    generation: u64,
    pub item: Item,
    epoch: Rc<Cell<Option<u64>>>,
    consumed: Rc<Cell<bool>>,
}
#[derive(Default)]
pub(super) struct DragState {
    owner: Rc<()>, next: u64, generation: u64,
    active: Option<SessionDrag>,
    pub hover: Option<(u64, Item, Landing)>,
}
impl DragState {
    pub fn payload(&self, scope: &BusinessScope, snapshot: &Snapshot, item: Item) -> SessionDrag {
        SessionDrag { owner: self.owner.clone(), scope: scope.clone(), revision: snapshot.revision,
            members: snapshot.members.clone(), generation: self.generation, item, epoch: Rc::new(Cell::new(None)), consumed: Rc::new(Cell::new(false)) }
    }
    fn matches(&self, drag: &SessionDrag, scope: &BusinessScope, snapshot: &Snapshot) -> bool {
        Rc::ptr_eq(&self.owner, &drag.owner) && &drag.scope == scope && scope.active
            && drag.generation == self.generation && drag.revision == snapshot.revision && drag.members == snapshot.members
            && snapshot.draggable(&drag.item) && !drag.consumed.get()
    }
    pub fn begin(&mut self, drag: &SessionDrag, scope: &BusinessScope, snapshot: &Snapshot) {
        if !self.matches(drag, scope, snapshot) || drag.epoch.get().is_some() { return; }
        if let Some(old) = self.active.take() { self.clear(&old); old.consumed.set(true); }
        let Some(next) = self.next.checked_add(1) else { return; };
        self.next = next; drag.epoch.set(Some(next)); self.active = Some(drag.clone());
    }
    pub fn valid(&self, drag: &SessionDrag, scope: &BusinessScope, snapshot: &Snapshot) -> bool {
        self.matches(drag, scope, snapshot) && self.active.as_ref().is_some_and(|active|
            Rc::ptr_eq(&active.epoch, &drag.epoch) && active.epoch.get() == drag.epoch.get())
    }
    pub fn sync(&mut self, scope: &BusinessScope, snapshot: &Snapshot) {
        if self.active.as_ref().is_some_and(|drag| !self.matches(drag, scope, snapshot)) { self.retire(); }
    }
    pub fn retire(&mut self) {
        self.generation = self.generation.saturating_add(1);
        if let Some(drag) = self.active.take() { self.clear(&drag); drag.consumed.set(true); }
    }
    /// A delayed callback from an older gesture only clears its own epoch.
    pub fn clear(&mut self, drag: &SessionDrag) {
        if self.hover.as_ref().is_some_and(|(epoch, _, _)| Some(*epoch) == drag.epoch.get()) { self.hover = None; }
        if self.active.as_ref().is_some_and(|active| Rc::ptr_eq(&active.epoch, &drag.epoch)) { self.active = None; }
    }
    pub fn leave(&mut self, drag: &SessionDrag, target: &Item) -> bool {
        if self.hover.as_ref().is_some_and(|(epoch, item, _)| Some(*epoch) == drag.epoch.get() && item == target) {
            self.hover = None; true
        } else { false }
    }
    pub fn hover(&mut self, drag: &SessionDrag, target: Item, landing: Landing) {
        if let Some(epoch) = drag.epoch.get() { self.hover = Some((epoch, target, landing)); }
    }
    pub fn consume(&mut self, drag: &SessionDrag, scope: &BusinessScope, snapshot: &Snapshot, landing: &Landing) -> Option<Value> {
        if !self.valid(drag, scope, snapshot) { self.clear(drag); return None; }
        let change = snapshot.drop_change(&drag.item, landing);
        drag.consumed.set(true); self.clear(drag); change
    }
}
impl Snapshot {
    pub(super) fn build_members(&self) -> Value {
        // Titles/previews/statistics are deliberately absent: equivalent discovery
        // clones keep the current gesture. Source order and actual identities count.
        json!({"cwd":self.cwd,
            "folders":self.folders.iter().map(|f| json!([f.id,f.parent,f.collapsed,f.order])).collect::<Vec<_>>(),
            "sessions":self.sessions.iter().map(|s| json!([s.path,s.identity,s.temporary,s.deleting,s.folder,s.archived,s.order])).collect::<Vec<_>>()})
    }
    pub(super) fn draggable(&self, item: &Item) -> bool { match item {
        Item::Folder(id) => self.folder(id).is_some(),
        Item::Session(path) => self.session(path).is_some_and(|s| s.discovered && s.identity.is_some() && !s.archived && !s.temporary && !s.deleting),
    } }
    pub fn drop_change(&self, source: &Item, landing: &Landing) -> Option<Value> {
        if !self.draggable(source) { return None; }
        let parent = self.parent(source)?;
        match landing {
            Landing::Before(target) | Landing::After(target) => {
                if target == source || !self.draggable(target) || self.parent(target)? != parent { return None; }
                let mut items = self.siblings(parent.as_deref());
                if items.iter().any(|item| !self.draggable(item)) { return None; }
                let index = items.iter().position(|item| item == source)?; items.remove(index);
                let target_index = items.iter().position(|item| item == target)?;
                let destination = target_index + usize::from(matches!(landing, Landing::After(_)));
                if destination == index { return None; }
                items.insert(destination, source.clone());
                let mut change = Item::reorder(&self.cwd, parent.as_deref(), &items);
                change["expectedRevision"] = json!(self.revision);
                Some(change)
            }
            Landing::Into(destination) => {
                if parent == *destination { return None; }
                if let Some(id) = destination { if self.folder(id).is_none() { return None; } }
                Some(match source {
                    Item::Folder(id) => {
                        let mut ancestor = destination.as_deref();
                        while let Some(current) = ancestor {
                            if current == id { return None; }
                            ancestor = self.folder(current)?.parent.as_deref();
                        }
                        let mut change = json!({"type":"moveFolder","id":id});
                        if let Some(parent) = destination { change["parentId"] = json!(parent); } change
                    },
                    Item::Session(path) => json!({"type":"setSession","cwd":self.cwd,"path":path,"folderId":destination}),
                })
            }
        }
    }
}
/// The drop callback re-evaluates the pointer against the most recent actual
/// row bounds, rather than trusting hover's previously selected intent.
pub(super) fn landing(target: &Item, point: Point<Pixels>, bounds: Option<Bounds<Pixels>>) -> Landing {
    let Some(bounds) = bounds.filter(|b| b.size.height > px(0.)) else { return match target {
        Item::Folder(id) => Landing::Into(Some(id.clone())), _ => Landing::Before(target.clone()),
    }; };
    let fraction = (point.y - bounds.origin.y) / bounds.size.height;
    if matches!(target, Item::Folder(_)) && (0.25..=0.75).contains(&fraction) {
        let Item::Folder(id) = target else { unreachable!() }; Landing::Into(Some(id.clone()))
    } else if fraction < 0.5 { Landing::Before(target.clone()) } else { Landing::After(target.clone()) }
}
pub(crate) struct DragPreview(String, NativePalette);
impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let c = self.1.colors();
        let contrast = self.1 == NativePalette::Contrast;
        div().relative().p_2().rounded(px(CARD_RADIUS)).text_color(rgb(c.text))
            .when(contrast, |d| d.bg(rgb(c.panel)))
            .when(!contrast, |d| d.child(crate::controls::content_glass::surface(
                crate::controls::content_glass::SurfaceLevel::Raised, CARD_RADIUS)))
            .child(self.0.clone())
    }
}
pub(crate) fn preview(label: String, palette: NativePalette, _: &mut Window, cx: &mut App) -> Entity<DragPreview> { cx.new(|_| DragPreview(label, palette)) }

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Snapshot { Snapshot::parse(&json!({"cwd":"/w","organization":{"version":1,"revision":7,
        "folders":[{"cwd":"/w","id":"f","name":"F"},{"cwd":"/w","id":"child","name":"C","parentId":"f"}],"sessions":[]},
        "sessions":[{"cwd":"/w","path":"/a","sessionId":"a"},{"cwd":"/w","path":"/b","sessionId":"b"}],"unsupported":["copy","fork","revert","rename","delete","migrate"]}), "/w").unwrap() }
    fn scope() -> BusinessScope { BusinessScope { target: Some(ConversationTarget {
        cwd:"/w".into(),session_path:Some("/a".into()),session_id:Some("a".into()) }),epoch:1,selection:2,active:true } }
    #[test]
    fn collapsed_rows_keep_ordered_siblings_for_drop_without_exposing_descendants() {
        let mut snapshot = fixture();
        snapshot.folders[0].collapsed = true;
        snapshot.folders[0].order = Some(1);
        snapshot.sessions[0].folder = Some("f".into());
        let folder = Item::Folder("f".into());
        let child = Item::Folder("child".into());
        let session = Item::Session("/a".into());
        assert_eq!(snapshot.tree().visible.iter().map(|&(m, d)| (snapshot.item(m), d)).collect::<Vec<_>>(),
            [(folder, 0), (Item::Session("/b".into()), 0)]);
        assert_eq!(snapshot.siblings(Some("f")), [session.clone(), child.clone()]);
        assert!(snapshot.drop_change(&session, &Landing::Before(child.clone())).is_none());
        assert!(snapshot.drop_change(&session, &Landing::After(child)).is_some());
    }

    #[test]
    fn mixed_reorder_uses_complete_current_siblings_and_preserves_tree() {
        let snapshot = fixture(); let folder = Item::Folder("f".into()); let a = Item::Session("/a".into());
        let change = snapshot.drop_change(&folder, &Landing::Before(a.clone())).unwrap();
        assert_eq!(change["expectedRevision"],7); assert_eq!(change["items"],json!([{"kind":"folder","id":"f"},{"kind":"session","path":"/a"},{"kind":"session","path":"/b"}]));
        assert_eq!(snapshot.folders[1].parent.as_deref(),Some("f"));
        assert!(snapshot.drop_change(&a,&Landing::Before(Item::Folder("child".into()))).is_none());
        assert!(snapshot.drop_change(&folder,&Landing::Into(Some("child".into()))).is_none());
        assert_eq!(snapshot.drop_change(&a,&Landing::Into(Some("f".into()))).unwrap()["folderId"],"f");
        assert!(snapshot.drop_change(&a,&Landing::Into(None)).is_none());
        let after = snapshot.drop_change(&a,&Landing::After(folder.clone())).unwrap();
        assert_eq!(after["items"],json!([{"kind":"session","path":"/b"},{"kind":"folder","id":"f"},{"kind":"session","path":"/a"}]));
        let mut moved = fixture(); moved.sessions[0].folder = Some("f".into());
        assert!(moved.drop_change(&a,&Landing::Into(None)).unwrap()["folderId"].is_null());
        moved.sessions[0].deleting = true; assert!(moved.drop_change(&a,&Landing::Into(None)).is_none());
        moved.sessions[0].deleting = false; moved.sessions[0].temporary = true;
        assert!(moved.drop_change(&a,&Landing::Into(None)).is_none());
    }
    #[test]
    fn equivalence_keeps_receipt_membership_revision_owner_selection_retire_it() {
        let mut snapshot = fixture(); let scope = scope(); let mut state = DragState::default();
        let drag = state.payload(&scope,&snapshot,Item::Folder("f".into())); state.begin(&drag,&scope,&snapshot);
        snapshot.sessions[0].title = "new preview title".into(); state.sync(&scope,&snapshot); assert!(state.valid(&drag,&scope,&snapshot));
        let other = DragState::default(); assert!(!other.valid(&drag,&scope,&snapshot));
        let mut switched = scope.clone(); switched.selection += 1; assert!(!state.valid(&drag,&switched,&snapshot));
        snapshot.sessions.swap(0,1); snapshot.members = Rc::new(snapshot.build_members()); state.sync(&scope,&snapshot); assert!(!state.valid(&drag,&scope,&snapshot));
        let newer = state.payload(&scope,&snapshot,Item::Folder("f".into())); state.begin(&newer,&scope,&snapshot);
        state.hover(&newer,Item::Session("/a".into()),Landing::Before(Item::Session("/a".into())));
        state.clear(&drag); assert!(state.valid(&newer,&scope,&snapshot)); assert!(state.hover.is_some());
        assert!(state.consume(&newer,&scope,&snapshot,&Landing::Before(Item::Session("/a".into()))).is_some());
        assert!(state.consume(&newer,&scope,&snapshot,&Landing::Before(Item::Session("/a".into()))).is_none());
        let latest = state.payload(&scope,&snapshot,Item::Folder("f".into())); state.begin(&latest,&scope,&snapshot);
        snapshot.revision += 1; state.sync(&scope,&snapshot); assert!(!state.valid(&latest,&scope,&snapshot));
    }
    #[test]
    fn geometry_edges_sort_center_classifies() {
        let target = Item::Folder("f".into()); let bounds = gpui::Bounds { origin:gpui::point(px(0.),px(10.)),size:gpui::size(px(100.),px(40.)) };
        assert_eq!(landing(&target,gpui::point(px(1.),px(12.)),Some(bounds)),Landing::Before(target.clone()));
        assert_eq!(landing(&target,gpui::point(px(1.),px(30.)),Some(bounds)),Landing::Into(Some("f".into())));
        assert_eq!(landing(&target,gpui::point(px(1.),px(48.)),Some(bounds)),Landing::After(target));
    }
}
