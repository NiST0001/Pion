use std::time::Duration;
use crate::creation::CreationPage;

pub(super) use pion_ui::animation::SelectionFade;

pub(super) const TABS: [TabId; 3] = [TabId::Chat, TabId::Memory, TabId::Status];
pub(crate) const HOLD: Duration = Duration::from_millis(400);
const TITLE_FADE: Duration = Duration::from_millis(200);
pub(crate) const SLOP_SQUARED: f32 = 16.0;
pub(super) type Order = [TabId; TABS.len()];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TabId {
    Chat,
    Tasks,
    Memory,
    BotStatus,
    Status,
    Projects,
    Review,
    Terminal,
    GitTree,
    Creation(CreationPage),
}

impl TabId {
    pub(crate) fn bot_child(self) -> bool { matches!(self, Self::Memory | Self::BotStatus) }

    pub(crate) fn creation(self) -> Option<CreationPage> {
        if let Self::Creation(page) = self { Some(page) } else { None }
    }

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Tasks => "tasks",
            Self::Memory => "memory",
            Self::BotStatus => "botStatus",
            Self::Status => "status",
            Self::Projects => "projects",
            Self::Review => "review",
            Self::Terminal => "terminal",
            Self::GitTree => "gitCommitTree",
            Self::Creation(page) => match page {
                CreationPage::Home => "creation",
                CreationPage::Assets => "creation.assets",
                CreationPage::Entities => "creation.entities",
                CreationPage::Images => "creation.images",
                CreationPage::Video => "creation.video",
                CreationPage::Nodes => "creation.nodes",
                CreationPage::Permissions | CreationPage::Settings => unreachable!("internal creation route"),
            },
        }
    }

    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Chat => "对话",
            Self::Tasks => "任务",
            Self::Memory => "记忆",
            Self::BotStatus => "状态",
            Self::Status => "统计",
            Self::Projects => "项目",
            Self::Review => "审查",
            Self::Terminal => "终端",
            Self::GitTree => "提交树",
            Self::Creation(page) => super::oneiron::CREATION_LINKS[super::oneiron::creation_index(page)].1,
        }
    }
}

pub(super) fn index<const N: usize>(order: [TabId; N], id: TabId) -> usize {
    order.iter().position(|&tab| tab == id).expect("local tab permutation")
}

pub(super) fn parse_order(keys: &[&str]) -> Option<Order> {
    let keys: &[&str; TABS.len()] = keys.try_into().ok()?;
    let mut order = TABS;
    for (i, key) in keys.iter().enumerate() {
        let id = TABS.into_iter().find(|id| id.key() == *key)?;
        if order[..i].contains(&id) { return None; }
        order[i] = id;
    }
    Some(order)
}

pub(super) fn step(order: &[TabId], selected: TabId, backwards: bool) -> TabId {
    let n = order.len();
    let start = order.iter().position(|&id| id == selected).unwrap_or(if backwards { 0 } else { n - 1 });
    order[(start + if backwards { n - 1 } else { 1 }) % n]
}

pub(super) fn shortcut(order: impl AsRef<[TabId]>, selected: TabId, key: &str, control: bool, shift: bool) -> Option<TabId> {
    let order = order.as_ref();
    if order.is_empty() { return None; }
    match (control, shift, key.as_bytes()) {
        (false, backwards, b"tab") => Some(step(order, selected, backwards)),
        (true, false, [digit @ b'1'..=b'9']) => order.get(usize::from(digit - b'1')).copied(),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Slot(usize),
    Content,
    Neither,
}

#[derive(Clone, Copy)]
enum Phase {
    Press,
    Drag { at: [f32; 2], target: Target },
}

pub(super) struct Gesture {
    pub(super) tab: TabId,
    from: usize,
    origin: [f32; 2],
    down: Duration,
    phase: Phase,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Release {
    Cancel,
    Click(TabId),
    Reorder { from: usize, to: usize },
    Dock(TabId),
}

impl Gesture {
    pub(super) fn new(tab: TabId, from: usize, origin: [f32; 2], down: Duration) -> Self {
        Self { tab, from, origin, down, phase: Phase::Press }
    }

    fn moved(&self, [x, y]: [f32; 2]) -> bool {
        (x - self.origin[0]).powi(2) + (y - self.origin[1]).powi(2) > SLOP_SQUARED
    }

    pub(super) fn ready_age(&self, now: Duration) -> Option<Duration> {
        if self.dragging() { return None; }
        now.saturating_sub(self.down).checked_sub(HOLD)
    }

    pub(super) fn motion(&mut self, now: Duration, at: [f32; 2], target: Target) -> bool {
        if self.dragging() {
            self.phase = Phase::Drag { at, target };
        } else if self.moved(at) {
            if self.ready_age(now).is_none() { return false; }
            self.phase = Phase::Drag { at, target };
        }
        true
    }

    pub(super) fn drag_preview(&self) -> Option<([f32; 2], Target)> {
        match self.phase {
            Phase::Drag { at, target } => Some((at, target)),
            Phase::Press => None,
        }
    }

    pub(super) fn dragging(&self) -> bool { self.drag_preview().is_some() }

    pub(super) fn displayed<const N: usize>(&self, order: [TabId; N]) -> [TabId; N] {
        match self.drag_preview() {
            Some((_, Target::Slot(to))) => reorder(order, self.from, to),
            _ => order,
        }
    }

    pub(super) fn release(self, now: Duration, at: [f32; 2], target: Target) -> Release {
        match (self.phase, target) {
            (Phase::Drag { .. }, Target::Slot(to)) => Release::Reorder { from: self.from, to },
            (Phase::Drag { .. }, Target::Content) => Release::Dock(self.tab),
            (Phase::Press, Target::Slot(slot)) if slot == self.from && self.ready_age(now).is_none() && !self.moved(at) => Release::Click(self.tab),
            _ => Release::Cancel,
        }
    }
}

pub(super) fn title_progress(gesture: Option<&Gesture>, now: Duration) -> Option<(TabId, f32)> {
    let press = gesture.filter(|g| !g.dragging())?;
    let elapsed = now.saturating_sub(press.down).min(HOLD);
    Some((press.tab, (elapsed.as_secs_f64() / HOLD.as_secs_f64()) as f32))
}

pub(super) fn title_fade(published: f32, age: Duration) -> Option<f32> {
    if published <= 0.0 || age >= TITLE_FADE { return None; }
    let remaining = ((TITLE_FADE - age).as_secs_f64() / TITLE_FADE.as_secs_f64()) as f32;
    Some(published * remaining * remaining * (3.0 - 2.0 * remaining))
}

pub(super) fn reorder<const N: usize>(mut order: [TabId; N], from: usize, to: usize) -> [TabId; N] {
    if from < to { order[from..=to].rotate_left(1); }
    if from > to { order[to..=from].rotate_right(1); }
    order
}

#[cfg(test)]
mod tests {
    use super::*;
    use TabId::{Chat, Memory, Status};

    const START: [f32; 2] = [15.0, 10.0];
    const LAST: [f32; 2] = [55.0, 10.0];

    fn down() -> Gesture {
        Gesture::new(Chat, 0, START, Duration::ZERO)
    }

    #[test]
    fn hold_boundary_and_move_before_hold() {
        let before = Duration::from_millis(399);
        let threshold = Duration::from_millis(400);
        let mut early = down();
        assert_eq!(early.ready_age(before), None);
        assert!(!early.motion(before, LAST, Target::Slot(2)));
        assert_eq!(early.displayed(TABS), TABS);
        let mut ready = down();
        assert_eq!(ready.ready_age(threshold), Some(Duration::ZERO));
        assert!(ready.drag_preview().is_none());
        assert!(ready.motion(threshold, LAST, Target::Slot(2)));
        assert_eq!(ready.ready_age(threshold), None);
        assert_eq!(ready.displayed(TABS), [Memory, Status, Chat]);
    }

    #[test]
    fn title_brightness_tracks_hold_progress_then_stays_full() {
        let started = Duration::from_millis(250);
        let mut press = Gesture::new(Status, 2, LAST, started);
        let at = |ms| title_progress(Some(&press), started + Duration::from_millis(ms));
        assert_eq!(title_progress(None, HOLD), None);
        assert_eq!(title_progress(Some(&press), Duration::ZERO), Some((Status, 0.0)));
        for (ms, expected) in [(0, 0.0), (100, 0.25), (200, 0.5), (300, 0.75), (399, 0.9975),
            (400, 1.0), (401, 1.0), (4000, 1.0)] {
            assert_eq!(at(ms), Some((Status, expected)));
        }
        assert!(press.motion(started + HOLD, START, Target::Slot(0)));
        assert_eq!(title_progress(Some(&press), started + HOLD), None);
    }

    #[test]
    fn title_fade_eases_from_the_published_strength_and_retires_at_200_ms() {
        let at = |ms| title_fade(0.375, Duration::from_millis(ms));
        assert_eq!(title_fade(0.0, Duration::ZERO), None);
        assert_eq!(at(0), Some(0.375));
        assert_eq!(at(50), Some(0.31640625));
        assert_eq!(at(100), Some(0.1875));
        assert_eq!(at(150), Some(0.05859375));
        assert!(at(199).unwrap() > 0.0);
        assert_eq!(at(200), None);
        assert_eq!(at(201), None);
    }

    #[test]
    fn selection_cross_fade_reverses_from_displayed_amounts_and_snaps_when_immediate() {
        let mut tab = SelectionFade::default();
        let mut link = SelectionFade::default();
        assert_eq!(tab.advance(0., true, true), (1., false));
        assert_eq!(tab.advance(1., false, false), (1., true));
        assert_eq!(link.advance(1., true, false), (0., true));
        let (dimming, tab_active) = tab.advance(1.08, false, false);
        let (brightening, link_active) = link.advance(1.08, true, false);
        assert!(tab_active && link_active);
        assert!(dimming > 0. && dimming < 1. && brightening > 0. && brightening < 1.);
        assert_eq!(tab.advance(1.12, true, false), (dimming, true));
        assert_eq!(link.advance(1.12, false, false), (brightening, true));
        assert!(tab.advance(1.20, true, false).0 > dimming);
        assert!(link.advance(1.20, false, false).0 < brightening);
        assert_eq!(tab.advance(2., true, false), (1., false));
        assert_eq!(link.advance(2., false, false), (0., false));
        assert_eq!(tab.advance(3., false, true), (0., false));
        assert_eq!(link.advance(3., true, true), (1., false));
    }

    #[test]
    fn click_slop_long_press_and_drag_release_are_distinct() {
        let t = Duration::from_millis(399);
        let nearby = [18.0, 10.0];
        let mut click = down();
        assert!(click.motion(t, nearby, Target::Slot(0)));
        assert_eq!(click.release(t, nearby, Target::Slot(0)), Release::Click(Chat));
        assert_eq!(down().release(HOLD, START, Target::Slot(0)), Release::Cancel);
        let mut drag = down();
        assert!(drag.motion(HOLD, LAST, Target::Slot(2)));
        assert_eq!(drag.release(HOLD, START, Target::Slot(0)), Release::Reorder { from: 0, to: 0 });
    }

    #[test]
    fn outside_release_rolls_back_and_valid_drop_resolves_final_slot() {
        let mut drag = down();
        drag.motion(HOLD, LAST, Target::Slot(2));
        assert_eq!(drag.release(HOLD, [55.0, 500.0], Target::Neither), Release::Cancel);
        let mut drag = down();
        drag.motion(HOLD, LAST, Target::Slot(2));
        assert_eq!(drag.release(HOLD, [35.0, 10.0], Target::Slot(1)), Release::Reorder { from: 0, to: 1 });
        let mut drag = Gesture::new(Status, 2, LAST, Duration::ZERO);
        assert!(drag.motion(HOLD, START, Target::Slot(0)));
        assert_eq!(drag.displayed(TABS), [Status, Chat, Memory]);
    }

    #[test]
    fn content_clears_sort_preview_and_release_requests_dock_for_original_source() {
        let content = [55.0, 100.0];
        assert_eq!(down().release(HOLD, content, Target::Content), Release::Cancel);
        let mut drag = Gesture::new(Status, 2, LAST, Duration::ZERO);
        assert!(drag.motion(HOLD, START, Target::Slot(0)));
        assert!(drag.motion(HOLD, content, Target::Content));
        assert_eq!(drag.drag_preview(), Some((content, Target::Content)));
        assert_eq!(drag.displayed(TABS), TABS);
        assert_eq!(drag.release(HOLD, content, Target::Content), Release::Dock(Status));
    }

    #[test]
    fn persisted_order_requires_each_stable_key_once() {
        assert_eq!(parse_order(&["memory", "status", "chat"]), Some([Memory, Status, Chat]));
        assert_eq!(parse_order(&["chat", "memory"]), None);
        assert_eq!(parse_order(&["chat", "chat", "status"]), None);
        assert_eq!(parse_order(&["chat", "memory", "状态"]), None);
    }

    #[test]
    fn shortcuts_follow_committed_slots_and_skip_missing_slots() {
        let order = [Memory, Status, Chat];
        assert_eq!(shortcut(order, Chat, "1", true, false), Some(Memory));
        assert_eq!(shortcut(order, Chat, "3", true, false), Some(Chat));
        assert_eq!(shortcut(order, Chat, "tab", false, false), Some(Memory));
        assert_eq!(shortcut(order, Memory, "tab", false, false), Some(Status));
        assert_eq!(shortcut(order, Memory, "tab", false, true), Some(Chat));
        assert_eq!(shortcut(order, Chat, "tab", false, true), Some(Status));
        for key in ["4", "5", "6", "7", "8", "9", "0", "tab", "f12"] {
            assert_eq!(shortcut(order, Chat, key, true, false), None);
        }
        assert_eq!(shortcut(order, Chat, "1", true, true), None);
        assert_eq!(shortcut(order, Chat, "1", false, false), None);
    }
}
