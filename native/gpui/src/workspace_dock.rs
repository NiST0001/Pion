//! Retained tab groups and split geometry; no window or business state.
use crate::topbar::TabId;
use serde_json::{Map, Value, json};

pub(crate) const CLOSE_CROSS: f32 = 12.;
pub(crate) const CLOSE_ALONG: f32 = 24.;
const CLOSE_GAP: f32 = 4.;

type Insets = [[f32; 2]; 2];

const TABS: [TabId; 3] = [TabId::Chat, TabId::Memory, TabId::Status];
pub(crate) const PROFILE_PANES: [TabId; 4] = [TabId::Tasks, TabId::Review, TabId::Terminal, TabId::GitTree];
pub(crate) const ALL_TABS: [TabId; 8] = [TabId::Chat, TabId::Tasks, TabId::Memory, TabId::Status,
    TabId::Review, TabId::Terminal, TabId::GitTree, TabId::BotStatus];
// Creation routes join a group only on first use.
pub(crate) fn dock_tabs() -> impl Iterator<Item = TabId> {
    ALL_TABS.into_iter().chain(crate::topbar::CREATION_LINKS.map(|(page, _)| TabId::Creation(page)))
}

// Four optical divider slots in dock_view; additional tabs remain selectable in groups.
pub(crate) const MAX_DIVIDERS: usize = 4;
const MIN_SIZE: [f64; 2] = [260., 170.];
const MIN_RATIO: f32 = 0.08;
const MAX_RATIO: f32 = 0.92;
const VERSION: u64 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Axis { X, Y }

impl Axis {
    fn index(self) -> usize { match self { Self::X => 0, Self::Y => 1 } }

    pub(crate) fn strip_width(self) -> f32 {
        match self { Self::X => 16., Self::Y => 14. }
    }

    /// Leading edge of the centered close target across the strip.
    pub(crate) fn close_cross_offset(self) -> f32 {
        (self.strip_width() - CLOSE_CROSS) * 0.5
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CloseTarget {
    pub tab: TabId,
    pub second: bool,
    /// Center offset along the visible strip, in logical pixels.
    pub along: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Rect { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }

impl Rect {
    pub(crate) const UNIT: Self = Self { x: 0., y: 0., w: 1., h: 1. };

    /// Logical pixels, indexed by axis (x, y), then by leading/trailing edge.
    pub(crate) fn seam_insets(self) -> [[f32; 2]; 2] {
        // The raw tree uses f32; allow rounding at the workspace perimeter.
        const EPS: f32 = 4. * f32::EPSILON;
        let edges = |axis: Axis, start: f32, span: f32| {
            let half = axis.strip_width() * 0.5;
            [if start.abs() <= EPS { 0. } else { half },
             if (start + span - 1.).abs() <= EPS { 0. } else { half }]
        };
        [edges(Axis::X, self.x, self.w), edges(Axis::Y, self.y, self.h)]
    }

    /// Project a raw slot to the visible pane in workspace-normalized units.
    pub(crate) fn inset_to_pane(self, area: [f32; 2]) -> Self {
        let inset = |start: f32, span: f32, size: f32, [leading, trailing]: [f32; 2]| {
            if !size.is_finite() || size <= 0. { return (start, 0.); }
            let leading = (leading / size).min(span);
            (start + leading, (span - leading - trailing / size).max(0.))
        };
        let [x_edges, y_edges] = self.seam_insets();
        let (x, w) = inset(self.x, self.w, area[0], x_edges);
        let (y, h) = inset(self.y, self.h, area[1], y_edges);
        Self { x, y, w, h }
    }

    pub(crate) fn split(self, axis: Axis, ratio: f32) -> [Self; 2] {
        match axis {
            Axis::X => {
                let w = self.w * ratio;
                [Self { w, ..self }, Self { x: self.x + w, w: self.w - w, ..self }]
            }
            Axis::Y => {
                let h = self.h * ratio;
                [Self { h, ..self }, Self { y: self.y + h, h: self.h - h, ..self }]
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Divider {
    /// Opaque within the current tree. Internally root = 1, children = 2p and 2p+1.
    pub path: u8,
    pub axis: Axis,
    /// Full rectangle of the split, not the divider hit strip.
    pub rect: Rect,
    pub ratio: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edge { Left, Right, Top, Bottom, Center }

impl Edge {
    /// `x` and `y` are relative to the visible target panel, both in [0, 1].
    pub(crate) fn at(x: f32, y: f32) -> Self {
        if !(0. ..=1.).contains(&x) || !(0. ..=1.).contains(&y) {
            return Self::Center;
        }
        let mut nearest = (Self::Left, x);
        for candidate in [(Self::Right, 1. - x), (Self::Top, y), (Self::Bottom, 1. - y)] {
            if candidate.1 < nearest.1 { nearest = candidate; }
        }
        if nearest.1 <= 0.26 { nearest.0 } else { Self::Center }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DockLayout(Node);

#[derive(Clone, Debug, PartialEq)]
enum Node {
    Group { tabs: Vec<TabId>, active: TabId },
    Split { axis: Axis, ratio: f32, first: Box<Node>, second: Box<Node> },
}

impl Default for DockLayout {
    fn default() -> Self { Self::single(TabId::Chat) }
}

impl DockLayout {
    /// Fold hidden branches for paint, recording the surviving split's retained path.
    /// Projects live in the main shell; the retained Chat slot hosts the glass tabs.
    pub(crate) fn project(dock: &pion_native_dev::p7_dock::Dock) -> (Self, Vec<(u8, u8)>) {
        use pion_native_dev::p7_display::DockNode;
        fn fold(dock: &pion_native_dev::p7_dock::Dock, node: &DockNode, path: u8) -> Option<(Node, Vec<u8>)> {
            match node {
                DockNode::Panel(name) => {
                    let panel = [TabId::Chat, TabId::Review, TabId::Terminal, TabId::GitTree]
                        .into_iter().find(|tab| tab.key() == name && dock.shown(name))?;
                    let tabs = vec![panel];
                    Some((Node::Group { tabs, active: panel }, Vec::new()))
                }
                DockNode::Split { axis, ratio, first, second } => {
                    match (fold(dock, first, path * 2), fold(dock, second, path * 2 + 1)) {
                        (Some((first, a)), Some((second, b))) => Some((Node::split(if axis == "x" { Axis::X } else { Axis::Y }, *ratio as f32, first, second),
                            std::iter::once(path).chain(a).chain(b).collect())),
                        (a, b) => a.or(b),
                    }
                }
            }
        }
        let (root, paths) = fold(dock, &dock.root, 1).unwrap_or((Self::default().0, Vec::new()));
        let projected = Self(root).with_profile_tabs();
        let paths = projected.dividers().into_iter().map(|d| d.path).zip(paths).collect();
        (projected, paths)
    }

    /// Add unsplit business tabs to the Chat group without changing any slots.
    pub(crate) fn with_profile_tabs(mut self) -> Self {
        let missing: Vec<_> = ALL_TABS.into_iter().filter(|&tab| !self.contains(tab)).collect();
        if let Some(path) = self.0.group_path(TabId::Chat, false, 1)
            && let Some(Node::Group { tabs, .. }) = self.0.at_mut(path) {
            tabs.extend(missing);
            tabs.sort_by_key(|id| dock_tabs().position(|tab| tab == *id));
        }
        self
    }

    pub(crate) fn contains(&self, tab: TabId) -> bool { self.0.group_path(tab, false, 1).is_some() }

    pub(crate) fn profile_tabs(&self) -> bool { PROFILE_PANES.iter().all(|&tab| self.contains(tab)) }

    pub(crate) fn has_creation(&self) -> bool {
        crate::topbar::CREATION_LINKS.iter().any(|&(page, _)| self.contains(TabId::Creation(page)))
    }

    pub(crate) fn without_creation(mut self) -> Self {
        for tab in dock_tabs().filter(|tab| tab.creation().is_some()) {
            self.0 = self.0.remove(tab).expect("workspace retains Chat");
        }
        self
    }

    /// Focus follows an already displayed tab. A hidden tool opens in the
    /// focused pane. Chat returns to its own pane so sidebar session navigation
    /// leaves the other panes as displayed.
    pub(crate) fn select_in_pane(&mut self, tab: TabId, focused: TabId) {
        if self.0.group_path(tab, true, 1).is_some() { return; }
        if tab == TabId::Chat {
            self.select(tab);
            return;
        }
        let source = self.0.group_path(tab, false, 1);
        let Some(target) = self.0.group_path(focused, true, 1) else { return; };
        if source != Some(target) {
            if let Some(Node::Group { tabs, .. }) = source.and_then(|path| self.0.at_mut(path)) {
                tabs.retain(|&id| id != tab);
            }
            if let Some(Node::Group { tabs, .. }) = self.0.at_mut(target) {
                *tabs = dock_tabs().filter(|id| *id == tab || tabs.contains(id)).collect();
            }
        }
        self.select(tab);
    }

    /// The compact projection always retains its selected leaf's identity.
    pub(crate) fn single(tab: TabId) -> Self {
        let tabs = if TABS.contains(&tab) { TABS.to_vec() } else { vec![tab] };
        Self(Node::Group { tabs, active: tab })
    }

    pub(crate) fn select(&mut self, tab: TabId) {
        if let Some(path) = self.0.group_path(tab, false, 1) {
            if let Some(Node::Group { active, .. }) = self.0.at_mut(path) { *active = tab; }
        }
    }

    pub(crate) fn is_split(&self) -> bool { matches!(self.0, Node::Split { .. }) }

    /// Current tab for each displayed pane, with raw workspace-normalized slots.
    /// Seam insets are applied separately by the renderer.
    pub(crate) fn panels(&self) -> Vec<(TabId, Rect)> {
        let mut panels = Vec::with_capacity(TABS.len());
        self.0.visit(Rect::UNIT, 1, &mut |node, rect, _| {
            if let Node::Group { active, .. } = node { panels.push((*active, rect)); }
        });
        panels
    }

    pub(crate) fn dividers(&self) -> Vec<Divider> {
        let mut dividers = Vec::with_capacity(TABS.len() - 1);
        self.0.visit(Rect::UNIT, 1, &mut |node, rect, path| {
            if let Node::Split { axis, ratio, .. } = node {
                dividers.push(Divider { path, axis: *axis, rect, ratio: *ratio });
            }
        });
        dividers
    }

    /// Each button belongs to the pane spanning that entire side of the strip.
    pub(crate) fn close_targets(&self, path: u8) -> [Option<CloseTarget>; 2] {
        let Some(Node::Split { axis, first, second, .. }) = self.0.at(path) else { return [None; 2]; };
        let tabs = [first.seam_tab(*axis, true), second.seam_tab(*axis, false)];
        let step = if tabs.iter().all(Option::is_some) { (CLOSE_ALONG + CLOSE_GAP) * 0.5 } else { 0. };
        std::array::from_fn(|side| tabs[side].map(|tab| CloseTarget {
            tab, second: side == 1, along: if side == 1 { step } else { -step },
        }))
    }

    pub(crate) fn preview(&self, source: TabId, target: TabId, edge: Edge, area: [f32; 2]) -> Option<Self> {
        let source_path = self.0.group_path(source, false, 1);
        if source_path.is_none() && !(source.creation().is_some() && self.profile_tabs()) { return None; }
        let target_path = self.0.group_path(target, true, 1)?;
        let mut next = self.clone();
        if edge == Edge::Center {
            let source_path = source_path?;
            if source_path == target_path { return None; }
            next.0.at_mut(source_path)?.exchange(source, target);
            next.0.at_mut(target_path)?.exchange(target, source);
        } else {
            let axis = if matches!(edge, Edge::Left | Edge::Right) { Axis::X } else { Axis::Y };
            let before = matches!(edge, Edge::Left | Edge::Top);
            next.0 = next.0.remove(source)?;
            // For a self-edge drop use any surviving sibling from the original group.
            // A singleton has no such anchor. For a cross-group drop, compaction can
            // change the target path, so resolve its identity again.
            let anchor = if source != target {
                target
            } else if let Node::Group { tabs, .. } = self.0.at(target_path)? {
                tabs.iter().copied().find(|&tab| tab != source)?
            } else { return None; };
            let path = next.0.group_path(anchor, false, 1)?;
            let group = next.0.at_mut(path)?;
            let singleton = Node::Group { tabs: vec![source], active: source };
            let (first, second) = if before { (singleton, group.clone()) } else { (group.clone(), singleton) };
            *group = Node::split(axis, 0.5, first, second);
        }
        (next != *self && next.dividers().len() <= MAX_DIVIDERS && next.fits(area)).then_some(next)
    }

    pub(crate) fn close_target(&self, divider: u8, tab: TabId) -> Option<CloseTarget> {
        self.close_targets(divider).into_iter().flatten().find(|target| target.tab == tab)
    }

    /// A middle pane can close across either seam. Transfer its tabs and extent
    /// across the chosen divider, then collapse its now-empty parent split.
    pub(crate) fn close_pane(&self, divider: u8, tab: TabId) -> Option<(Self, TabId)> {
        let target = self.close_target(divider, tab)?;
        let split = self.0.at(divider)?;
        let leaf = split.group_path(tab, true, 1)?;
        let (Node::Group { tabs, .. }, span, _) = split.locate(leaf, [1.; 2], [[0.; 2]; 2])? else { return None; };
        let mut next = self.clone();
        let split = next.0.at_mut(divider)?;
        let Node::Split { axis, ratio, first, second } = split else { return None; };
        let opposite = if target.second { &mut *first } else { &mut *second };
        let neighbour = opposite.absorb_at_seam(*axis, target.second, tabs);
        let cut = f64::from(*ratio);
        let extent = span[axis.index()];
        let mut next_cut = if target.second { cut + extent } else { cut - extent };
        // A direct child takes this split with it. Otherwise the split survives
        // at the far edge of the closed pane. Rebase children on its stored cut.
        if leaf / 2 != 1 {
            *ratio = inward_ratio(next_cut, !target.second).clamp(MIN_RATIO, MAX_RATIO);
            next_cut = f64::from(*ratio);
        }
        first.move_edge(*axis, true, cut, next_cut);
        second.move_edge(*axis, false, 1. - cut, 1. - next_cut);
        split.promote_sibling(leaf)?;
        Some((next, neighbour))
    }

    pub(crate) fn fits(&self, area: [f32; 2]) -> bool {
        area.into_iter().zip(self.0.minimum([[0.; 2]; 2])).all(|(actual, minimum)| {
            // Allow only subpixel rounding from storing a divider ratio in f32.
            actual.is_finite() && f64::from(actual) + 0.0001 >= minimum
        })
    }

    pub(crate) fn resized(&self, path: u8, ratio: f32, area: [f32; 2]) -> Option<Self> {
        if !ratio.is_finite() || area.into_iter().any(|n| !n.is_finite() || n <= 0.) { return None; }
        let (Node::Split { axis, first, second, .. }, span, insets) =
            self.0.locate(path, area.map(f64::from), [[0.; 2]; 2])? else { return None; };
        let i = axis.index();
        let [a, b] = split_insets(insets, *axis);
        let lo = (first.minimum(a)[i] / span[i]).max(f64::from(MIN_RATIO));
        let hi = (1. - second.minimum(b)[i] / span[i]).min(f64::from(MAX_RATIO));
        let (min, max) = (inward_ratio(lo, true), inward_ratio(hi, false));
        if min > max { return None; }
        let mut next = self.clone();
        let Node::Split { ratio: current, .. } = next.0.at_mut(path)? else { return None; };
        *current = ratio.clamp(min, max);
        (next != *self && next.fits(area)).then_some(next)
    }

    pub(crate) fn from_json(value: &Value) -> Option<Self> {
        if value.get("version")?.as_u64()? != VERSION { return None; }
        let mut seen = Vec::with_capacity(ALL_TABS.len());
        let node = Node::from_json(value.get("root")?, &mut seen, MAX_DIVIDERS)?;
        let layout = Self(node);
        // Older profiles keep their pane tree and active tabs.
        if layout.dividers().len() > MAX_DIVIDERS { return None; }
        if (!seen.contains(&TabId::BotStatus) || !seen.contains(&TabId::Tasks)) && ALL_TABS.iter()
            .filter(|&&tab| !matches!(tab, TabId::BotStatus | TabId::Tasks)).all(|tab| seen.contains(tab)) {
            return Some(layout.with_profile_tabs());
        }
        let valid_tabs = ALL_TABS.iter().all(|tab| seen.contains(tab))
            || (seen.len() == TABS.len() && TABS.iter().all(|tab| seen.contains(tab)));
        valid_tabs.then_some(layout)
    }

    pub(crate) fn to_json(&self, previous: Option<&Value>) -> Value {
        let promoted = previous.and_then(|v| self.previous_after_close(v));
        let root = self.0.to_json(promoted.as_ref().or_else(|| previous.and_then(|v| v.get("root"))));
        let mut o = extension_object(previous, &["version", "root"]);
        o.insert("version".into(), json!(VERSION));
        o.insert("root".into(), root);
        Value::Object(o)
    }

    // Keep opaque fields with the promoted subtree when the saved tree differs
    // by a single close. Other changes retain the existing path-based policy.
    fn previous_after_close(&self, previous: &Value) -> Option<Value> {
        let saved = Self::from_json(previous)?;
        let panels = self.panels();
        if saved.panels().len() != panels.len() + 1 { return None; }
        let targets = saved.dividers().into_iter().flat_map(|d| {
            saved.close_targets(d.path).into_iter().flatten().map(move |t| (d.path, t.tab))
        });
        for (divider, closed) in targets {
            let path = saved.0.group_path(closed, true, 1)?;
            // A close never activates a tab from the removed group. Use ownership
            // to disambiguate even when selection changed since the last save.
            if panels.iter().any(|&(active, _)| saved.0.group_path(active, false, 1) == Some(path)) {
                continue;
            }
            let (mut candidate, _) = saved.close_pane(divider, closed)?;
            for &(active, _) in &panels { candidate.select(active); }
            if candidate != *self { continue; }
            let mut root = previous.get("root")?.clone();
            let mut parent = &mut root;
            let mut remaining = path / 2;
            while let Some((second, rest)) = child_step(remaining) {
                parent = parent.get_mut(if second { "second" } else { "first" })?;
                remaining = rest;
            }
            let mut sibling = parent.get(if path % 2 == 0 { "second" } else { "first" })?.clone();
            for (key, value) in extension_object(Some(parent), &["type", "axis", "ratio", "first", "second"]) {
                sibling.as_object_mut()?.entry(key).or_insert(value);
            }
            *parent = sibling;
            return Some(root);
        }
        None
    }
}

fn extension_object(previous: Option<&Value>, owned: &[&str]) -> Map<String, Value> {
    previous.and_then(Value::as_object).into_iter().flatten()
        .filter(|(key, _)| !owned.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone())).collect()
}

// Decode a binary heap path one bit at a time, ignoring the leading 1.
fn child_step(path: u8) -> Option<(bool, u8)> {
    if path < 2 { return None; }
    let bit = 1u8 << (u8::BITS - 2 - path.leading_zeros());
    Some((path & bit != 0, bit | (path & (bit - 1))))
}

// Round toward the movable pane. Losing even one f32 step on a fixed pane
// at its minimum size can switch the whole workspace to the compact layout.
fn inward_ratio(bound: f64, keep_first: bool) -> f32 {
    let ratio = bound as f32;
    if keep_first && f64::from(ratio) < bound { ratio.next_up() }
    else if !keep_first && f64::from(ratio) > bound { ratio.next_down() }
    else { ratio }
}

// Keep inherited pane edges on each child; only the new shared edges change.
fn split_insets(insets: Insets, axis: Axis) -> [Insets; 2] {
    let [mut first, mut second] = [insets; 2];
    let half = axis.strip_width() * 0.5;
    first[axis.index()][1] = half;
    second[axis.index()][0] = half;
    [first, second]
}

impl Node {
    fn split(axis: Axis, ratio: f32, first: Self, second: Self) -> Self {
        Self::Split { axis, ratio, first: Box::new(first), second: Box::new(second) }
    }

    fn group_path(&self, tab: TabId, visible: bool, path: u8) -> Option<u8> {
        match self {
            Self::Group { tabs, active } => (if visible { *active == tab } else { tabs.contains(&tab) }).then_some(path),
            Self::Split { first, second, .. } => first.group_path(tab, visible, path * 2)
                .or_else(|| second.group_path(tab, visible, path * 2 + 1)),
        }
    }

    fn at(&self, path: u8) -> Option<&Self> {
        self.locate(path, [1., 1.], [[0.; 2]; 2]).map(|(node, _, _)| node)
    }

    fn locate(&self, path: u8, mut span: [f64; 2], insets: Insets) -> Option<(&Self, [f64; 2], Insets)> {
        if path == 1 { return Some((self, span, insets)); }
        let (right, rest) = child_step(path)?;
        let Self::Split { axis, ratio, first, second } = self else { return None; };
        let ratio = f64::from(*ratio);
        span[axis.index()] *= if right { 1. - ratio } else { ratio };
        let [a, b] = split_insets(insets, *axis);
        let (child, insets) = if right { (second, b) } else { (first, a) };
        child.locate(rest, span, insets)
    }

    fn at_mut(&mut self, path: u8) -> Option<&mut Self> {
        if path == 1 { return Some(self); }
        let (right, rest) = child_step(path)?;
        let Self::Split { first, second, .. } = self else { return None; };
        (if right { second } else { first }).at_mut(rest)
    }

    fn visit(&self, rect: Rect, path: u8, f: &mut impl FnMut(&Self, Rect, u8)) {
        f(self, rect, path);
        if let Self::Split { axis, ratio, first, second } = self {
            let [a, b] = rect.split(*axis, *ratio);
            first.visit(a, path * 2, f);
            second.visit(b, path * 2 + 1, f);
        }
    }

    fn minimum(&self, insets: Insets) -> [f64; 2] {
        let Self::Split { axis, ratio, first, second } = self else {
            return std::array::from_fn(|i| MIN_SIZE[i] + f64::from(insets[i][0] + insets[i][1]));
        };
        let i = axis.index();
        let [a, b] = split_insets(insets, *axis);
        let (mut a, mut b) = (first.minimum(a), second.minimum(b));
        a[i] /= f64::from(*ratio);
        b[i] /= 1. - f64::from(*ratio);
        [a[0].max(b[0]), a[1].max(b[1])]
    }

    fn exchange(&mut self, outgoing: TabId, incoming: TabId) {
        if let Self::Group { tabs, active } = self {
            *tabs = dock_tabs().filter(|&id| id == incoming || (id != outgoing && tabs.contains(&id))).collect();
            *active = incoming;
        }
    }

    fn seam_tab(&self, seam_axis: Axis, trailing: bool) -> Option<TabId> {
        match self {
            Self::Group { active, .. } => Some(*active),
            Self::Split { axis, first, second, .. } if *axis == seam_axis => {
                let edge = if trailing { second } else { first };
                edge.seam_tab(seam_axis, trailing)
            }
            // A perpendicular split puts multiple panes against this edge.
            Self::Split { .. } => None,
        }
    }

    /// Move one outer edge while keeping parallel interior cuts in place.
    fn move_edge(&mut self, seam_axis: Axis, trailing: bool, span: f64, next_span: f64) {
        let Self::Split { axis, ratio, first, second } = self else { return; };
        if *axis != seam_axis { return; }
        let cut = span * f64::from(*ratio);
        let bound = if trailing { cut / next_span } else { 1. - (span - cut) / next_span };
        *ratio = inward_ratio(bound, trailing).clamp(MIN_RATIO, MAX_RATIO);
        let next_cut = next_span * f64::from(*ratio);
        if trailing { second.move_edge(seam_axis, true, span - cut, next_span - next_cut); }
        else { first.move_edge(seam_axis, false, cut, next_cut); }
    }

    fn promote_sibling(&mut self, path: u8) -> Option<()> {
        let parent = self.at_mut(path / 2)?;
        let Self::Split { first, second, .. } = parent else { return None; };
        let sibling = if path % 2 == 0 { second } else { first };
        *parent = sibling.as_ref().clone();
        Some(())
    }

    fn absorb_at_seam(&mut self, seam_axis: Axis, trailing: bool, closed: &[TabId]) -> TabId {
        match self {
            Self::Group { tabs, active } => {
                *tabs = dock_tabs().filter(|id| tabs.contains(id) || closed.contains(id)).collect();
                *active
            }
            Self::Split { axis, first, second, .. } => {
                // Across the seam both children touch it: prefer the leading one.
                let nearest = if *axis == seam_axis && trailing { second } else { first };
                nearest.absorb_at_seam(seam_axis, trailing, closed)
            }
        }
    }

    fn remove(self, tab: TabId) -> Option<Self> {
        match self {
            Self::Group { mut tabs, active } => {
                tabs.retain(|&id| id != tab);
                let active = if active == tab { *tabs.first()? } else { active };
                Some(Self::Group { tabs, active })
            }
            Self::Split { axis, ratio, first, second } => match ((*first).remove(tab), (*second).remove(tab)) {
                (Some(a), Some(b)) => Some(Self::split(axis, ratio, a, b)),
                (a, b) => a.or(b),
            },
        }
    }

    fn from_json(v: &Value, seen: &mut Vec<TabId>, remaining_depth: usize) -> Option<Self> {
        let tab = |key: &Value| dock_tabs().find(|id| Some(id.key()) == key.as_str());
        match v.get("type")?.as_str()? {
            "group" => {
                let ids = v.get("tabs")?.as_array()?;
                if ids.is_empty() || ids.len() > dock_tabs().count() - seen.len() { return None; }
                let mut tabs = Vec::with_capacity(ids.len());
                for id in ids {
                    let id = tab(id)?;
                    if seen.contains(&id) { return None; }
                    seen.push(id);
                    tabs.push(id);
                }
                let active = tab(v.get("active")?)?;
                tabs = dock_tabs().filter(|id| tabs.contains(id)).collect();
                tabs.contains(&active).then_some(Self::Group { tabs, active })
            }
            "split" if remaining_depth > 0 => {
                let axis = match v.get("axis")?.as_str()? { "x" => Axis::X, "y" => Axis::Y, _ => return None };
                let ratio = v.get("ratio")?.as_f64()? as f32;
                if !(MIN_RATIO..=MAX_RATIO).contains(&ratio) { return None; }
                let first = Self::from_json(v.get("first")?, seen, remaining_depth - 1)?;
                let second = Self::from_json(v.get("second")?, seen, remaining_depth - 1)?;
                Some(Self::split(axis, ratio, first, second))
            }
            _ => None,
        }
    }

    fn to_json(&self, previous: Option<&Value>) -> Value {
        // Preserve opaque fields at surviving tree paths. Only the old type's
        // owned fields are removed; an unrelated extension is left alone.
        let old_split = previous.filter(|v| v.get("type").and_then(Value::as_str) == Some("split"));
        let mut o = if old_split.is_some() {
            extension_object(previous, &["type", "axis", "ratio", "first", "second"])
        } else {
            extension_object(previous, &["type", "tabs", "active"])
        };
        match self {
            Self::Group { tabs, active } => {
                o.insert("type".into(), json!("group"));
                o.insert("tabs".into(), json!(tabs.iter().map(|id| id.key()).collect::<Vec<_>>()));
                o.insert("active".into(), json!(active.key()));
            }
            Self::Split { axis, ratio, first, second } => {
                o.insert("type".into(), json!("split"));
                o.insert("axis".into(), json!(if *axis == Axis::X { "x" } else { "y" }));
                o.insert("ratio".into(), json!(ratio));
                o.insert("first".into(), first.to_json(old_split.and_then(|v| v.get("first"))));
                o.insert("second".into(), second.to_json(old_split.and_then(|v| v.get("second"))));
            }
        }
        Value::Object(o)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::topbar::TabId::{Chat, Memory, Status};
    const ROOM: [f32; 2] = [1000., 640.];

    #[test]
    fn task_tab_upgrades_old_profile_and_roundtrips_its_split() {
        let layout = DockLayout::default().with_profile_tabs();
        let mut old = layout.to_json(None);
        old["root"]["tabs"].as_array_mut().unwrap().retain(|v| v != "botStatus");
        assert_eq!(DockLayout::from_json(&old), Some(layout.clone()));
        old["root"]["tabs"].as_array_mut().unwrap().retain(|v| v != "tasks");
        let restored = DockLayout::from_json(&old).unwrap();
        assert_eq!(restored, layout);
        let split = restored.preview(TabId::Tasks, Chat, Edge::Right, ROOM).unwrap();
        assert_eq!(DockLayout::from_json(&split.to_json(Some(&old))), Some(split));
    }

    #[test]
    fn shared_group_selection_and_self_edge_split_then_three_panels() {
        let mut layout = DockLayout::default();
        assert_eq!(layout.panels(), vec![(Chat, Rect::UNIT)]);
        layout.select(Memory);
        assert!(layout.preview(Memory, Memory, Edge::Center, ROOM).is_none());
        let mut two = layout.preview(Memory, Memory, Edge::Right, ROOM).unwrap();
        assert_eq!(two.panels().iter().map(|p| p.0).collect::<Vec<_>>(), [Chat, Memory]);
        assert!(two.preview(Memory, Memory, Edge::Right, ROOM).is_none());
        two.select(Status);
        assert_eq!(two.panels()[0].0, Status);
        let three = two.preview(Status, Status, Edge::Bottom, ROOM).unwrap();
        assert_eq!(three.panels(), vec![
            (Chat, Rect { x: 0., y: 0., w: 0.5, h: 0.5 }),
            (Status, Rect { x: 0., y: 0.5, w: 0.5, h: 0.5 }),
            (Memory, Rect { x: 0.5, y: 0., w: 0.5, h: 1. }),
        ]);
        assert_eq!(three.panels().iter().map(|(_, r)| r.w * r.h).sum::<f32>(), 1.);
        assert_eq!(three.dividers().len(), 2);
        assert_eq!(three.close_targets(1), [None, Some(CloseTarget { tab: Memory, second: true, along: 0. })]);
        assert_eq!(three.close_targets(2), [
            Some(CloseTarget { tab: Chat, second: false, along: -14. }),
            Some(CloseTarget { tab: Status, second: true, along: 14. }),
        ]);
    }

    #[test]
    fn center_exchanges_and_edges_compact_empty_sources() {
        let initial = DockLayout::default();
        assert!(initial.preview(Memory, Chat, Edge::Center, ROOM).is_none());
        assert!(initial.preview(Status, Memory, Edge::Bottom, ROOM).is_none()); // hidden target
        let left = initial.preview(Memory, Chat, Edge::Left, ROOM).unwrap();
        assert!(left.preview(Memory, Chat, Edge::Left, ROOM).is_none());
        let swapped = left.preview(Memory, Chat, Edge::Center, ROOM).unwrap();
        assert_eq!(swapped.panels().iter().map(|p| p.0).collect::<Vec<_>>(), [Chat, Memory]);
        let moved = swapped.preview(Chat, Memory, Edge::Top, ROOM).unwrap();
        assert_eq!(moved.dividers()[0].axis, Axis::Y);
        assert_eq!(moved.dividers().len(), 1);
    }

    #[test]
    fn close_promotes_the_sibling_and_returns_tabs_at_the_seam() {
        // Leave space for both seams without clamping the requested 0.6 ratio.
        let wider = [1600., 640.];
        let two = DockLayout::default().preview(Memory, Chat, Edge::Right, wider).unwrap();
        let three = two.preview(Status, Chat, Edge::Right, wider).unwrap()
            .resized(2, 0.6, wider).unwrap();
        let (nested_close, neighbour) = three.close_pane(2, Status).unwrap();
        assert_eq!(neighbour, Chat);
        assert_eq!(nested_close.dividers(), two.dividers());

        let (mut next, neighbour) = three.close_pane(1, Memory).unwrap();
        assert_eq!(neighbour, Status); // The trailing leaf touches the removed right pane.
        assert_eq!(next.dividers(), vec![Divider { path: 1, axis: Axis::X, rect: Rect::UNIT, ratio: 0.3 }]);
        assert_eq!(next.panels().iter().map(|p| p.0).collect::<Vec<_>>(), [Chat, Status]);
        assert!(next.close_pane(1, Memory).is_none());
        next.select(Memory);
        assert_eq!(next.panels()[1].0, Memory);
        let (mut single, neighbour) = next.close_pane(1, Memory).unwrap();
        assert_eq!(neighbour, Chat);
        assert!(single.close_pane(1, Chat).is_none());
        single.select(Status);
        assert_eq!(single.panels(), vec![(Status, Rect::UNIT)]);
    }

    #[test]
    fn parallel_splits_merge_only_the_panes_touching_the_chosen_seam() {
        let area = [1600., 1000.];
        for edge in [Edge::Right, Edge::Bottom] {
            // (Chat | Status) | (Memory | Tasks), or the same stack vertically.
            let layout = DockLayout::default().with_profile_tabs()
                .preview(Memory, Chat, edge, area).unwrap()
                .preview(Status, Chat, edge, area).unwrap()
                .preview(TabId::Tasks, Memory, edge, area).unwrap();
            let before = layout.panels();
            let mut saved = layout.to_json(None);
            saved["root"]["first"]["first"]["future_chat"] = json!(1);
            saved["root"]["second"]["second"]["future_tasks"] = json!(2);
            let [left, right] = layout.close_targets(1).map(Option::unwrap);
            assert_eq!((left.tab, left.along, right.tab, right.along), (Status, -14., Memory, 14.));
            assert!(layout.close_pane(1, Chat).is_none());
            for (closed, kept) in [(Status, Memory), (Memory, Status)] {
                let (mut next, neighbour) = layout.close_pane(1, closed).unwrap();
                assert_eq!(neighbour, kept);
                let after = next.panels();
                assert_eq!(after[1].0, kept);
                for ((old, a), (new, b)) in [(before[0], after[0]), (before[3], after[2])] {
                    assert_eq!(old, new);
                    let bounds = |r: Rect| [r.x, r.y, r.w, r.h];
                    assert!(bounds(a).into_iter().zip(bounds(b)).all(|(x, y)| (x-y).abs() <= f32::EPSILON));
                }
                let encoded = next.to_json(Some(&saved));
                assert_eq!(DockLayout::from_json(&encoded).as_ref(), Some(&next));
                if closed == Status { assert_eq!(encoded["root"]["first"]["future_chat"], 1); }
                else { assert_eq!(encoded["root"]["second"]["future_tasks"], 2); }
                next.select(closed);
                assert_eq!(next.panels()[1].0, closed);
            }
        }
    }

    #[test]
    fn merge_keeps_a_minimum_width_outer_pane_in_split_view() {
        let area = [1440., 640.];
        let layout = DockLayout::default().preview(Memory, Chat, Edge::Right, area).unwrap()
            .preview(Status, Memory, Edge::Left, area).unwrap().resized(3, 1., area).unwrap();
        let (next, neighbour) = layout.close_pane(1, Chat).unwrap();
        assert_eq!(neighbour, Status);
        assert!(next.fits(area));
        assert!((next.panels()[1].1.w * area[0] - 268.).abs() < 0.001);
    }

    #[test]
    fn close_json_keeps_opaque_fields_on_the_promoted_subtree() {
        let two = DockLayout::default().preview(Memory, Chat, Edge::Right, ROOM).unwrap();
        let three = two.preview(Status, Chat, Edge::Bottom, ROOM).unwrap();
        let mut previous = three.to_json(None);
        previous["future_layout"] = json!(true);
        previous["root"]["future_root"] = json!(1);
        previous["root"]["first"]["future_split"] = json!(2);
        previous["root"]["first"]["first"]["future_chat"] = json!(3);
        let (next, _) = three.close_pane(1, Memory).unwrap();
        let encoded = next.to_json(Some(&previous));
        assert_eq!(encoded["future_layout"], json!(true));
        assert_eq!(encoded["root"]["future_root"], json!(1));
        assert_eq!(encoded["root"]["future_split"], json!(2));
        assert_eq!(encoded["root"]["first"]["future_chat"], json!(3));
        assert_eq!(DockLayout::from_json(&encoded), Some(next));
    }

    #[test]
    fn pane_insets_trim_internal_edges_only() {
        assert_eq!(Rect::UNIT.seam_insets(), [[0.; 2]; 2]);
        let rounded = Rect { x: f32::EPSILON, y: 0., w: 1. - 2. * f32::EPSILON, h: 1. };
        assert_eq!(rounded.seam_insets(), [[0.; 2]; 2]);
        let two = DockLayout::default().preview(Memory, Chat, Edge::Right, ROOM).unwrap();
        let three = two.preview(Status, Chat, Edge::Bottom, ROOM).unwrap();
        let panels = three.panels();
        assert_eq!(panels[0].1.seam_insets(), [[0., 8.], [0., 7.]]);
        assert_eq!(panels[1].1.seam_insets(), [[0., 8.], [7., 0.]]);
        assert_eq!(panels[2].1.seam_insets(), [[8., 0.], [0., 0.]]);
        let top = panels[0].1.inset_to_pane(ROOM);
        let bottom = panels[1].1.inset_to_pane(ROOM);
        let right = panels[2].1.inset_to_pane(ROOM);
        assert!(((right.x - top.x - top.w) * ROOM[0] - 16.).abs() < 0.001);
        assert!(((bottom.y - top.y - top.h) * ROOM[1] - 14.).abs() < 0.001);
        assert_eq!(right.h, 1.);
        assert!(three.fits([536., 354.]));
        assert!(!three.fits([535., 354.]));
        assert!(!three.fits([536., 353.]));
    }

    #[test]
    fn resize_clamps_to_the_nearest_feasible_ratio_at_both_edges() {
        let area = [1400., 640.];
        let split = DockLayout::default().preview(Memory, Chat, Edge::Right, area).unwrap();
        let min = (260. + 8.) / f64::from(area[0]); // Pane plus half the divider.
        let left = split.resized(1, 0., area).unwrap().dividers()[0].ratio;
        let right = split.resized(1, 1., area).unwrap().dividers()[0].ratio;
        assert!(f64::from(left) >= min && f64::from(left.next_down()) < min);
        assert!(f64::from(right) <= 1. - min && f64::from(right.next_up()) > 1. - min);
    }

    #[test]
    fn edge_bounds_small_window_and_recursive_resize_limits() {
        assert_eq!(Edge::at(0.26, 0.5), Edge::Left);
        assert_eq!(Edge::at(0.1, 0.1), Edge::Left);
        assert_eq!(Edge::at(0.95, 0.08), Edge::Right);
        assert_eq!(Edge::at(0.5, 0.5), Edge::Center);
        let initial = DockLayout::default();
        assert!(initial.preview(Memory, Chat, Edge::Right, [535., 350.]).is_none());
        let two = initial.preview(Memory, Chat, Edge::Right, ROOM).unwrap();
        assert!(two.fits([536., 170.]));
        assert!(!two.fits([536., 169.]));
        assert!(!two.fits([f32::NAN, 500.]));
        assert_eq!(DockLayout::single(Status).panels(), vec![(Status, Rect::UNIT)]);
        let wider = [1200., 640.];
        let three = two.preview(Status, Chat, Edge::Left, wider).unwrap();
        let dividers = three.dividers();
        let root = dividers[0].path;
        let nested = dividers[1].path;
        let shrunk = three.resized(root, 0., wider).unwrap();
        assert!(shrunk.fits(wider));
        let inner_width = |r: Rect| r.inset_to_pane(wider).w * wider[0];
        assert!(inner_width(shrunk.panels()[0].1) >= 260.);
        assert!((inner_width(shrunk.panels()[1].1) - 260.).abs() < 0.001);
        assert!(shrunk.resized(root, -1., wider).is_none());
        let resized = three.resized(nested, 1., wider).unwrap();
        assert!((inner_width(resized.panels()[1].1) - 260.).abs() < 0.001);
        assert!(three.resized(255, 0.5, wider).is_none());
        assert!(three.resized(nested, f32::INFINITY, wider).is_none());
    }
}
