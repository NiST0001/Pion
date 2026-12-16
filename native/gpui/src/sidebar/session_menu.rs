use gpui::{AnyElement, Bounds, Context, Div, FocusHandle, KeyDownEvent, MouseDownEvent, Pixels, Point, Role, Stateful, Window, div, point, prelude::*, px, rgb, rgba};
use gpui_base::Button;
use pion_native_dev::conversation_state::ConversationTarget;
use pion_ui::animation::ScalarTransition;

use crate::{chat_view::{OverlayGlass, overlay_glass_layer}, controls::primary_activation,
    glass_window::{RootView, RowTaskHistory}};
use super::{SidebarView, organizer::{FolderAction, FolderIntent, FolderTarget, RowOrganizerAction, SessionMenuIntent, SessionMenuOperation}, tree::{NodeKey, Row}};

const CORNER: f32 = 8.;
const ITEM_HEIGHT: f32 = 32.;
const HEADER_HEIGHT: f32 = 26.;
const PADDING: f32 = 5.;
const EDGE: f32 = 4.;

fn popup_axis(anchor: Pixels, extent: Pixels, viewport: Pixels) -> Pixels {
    let min = px(EDGE);
    let max = (viewport - extent - min).max(min);
    let origin = if anchor > max { anchor - extent } else { anchor };
    origin.clamp(min, max)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action { Open, History, Sort(bool), Project(super::ProjectAction), Folder(FolderAction), Session(SessionMenuOperation) }

impl Action {
    fn label(self) -> &'static str {
        match self {
            Self::Open => "打开会话",
            Self::Project(action) => action.title(),
            Self::Folder(FolderAction::Create) => "新建子文件夹…",
            Self::Folder(FolderAction::Rename) => "重命名文件夹…",
            Self::Folder(FolderAction::Move) => "移动文件夹…",
            Self::Folder(FolderAction::Delete) => "删除文件夹…",
            Self::Sort(true) => "开启排序模式",
            Self::Sort(false) => "退出排序模式",
            Self::Session(SessionMenuOperation::Favorite(false)) => "取消收藏",
            Self::Session(SessionMenuOperation::Favorite(true)) => "收藏会话",
            Self::History => "历史任务",
            Self::Session(SessionMenuOperation::DiscardLocalDraft) => "删除草稿",
            Self::Session(SessionMenuOperation::Archive) => "归档会话",
            Self::Session(SessionMenuOperation::Organize(action)) => match action {
                RowOrganizerAction::Move => "移到文件夹…",
                RowOrganizerAction::Rename => "重命名会话…",
                RowOrganizerAction::Copy => "从会话复制…",
                RowOrganizerAction::Fork => "从消息分叉…",
                RowOrganizerAction::Rewind => "查看撤销状态",
                RowOrganizerAction::Delete => "删除会话…",
            },
        }
    }
}

fn actions(favorite: Option<SessionMenuOperation>, history: bool) -> Vec<Action> {
    use RowOrganizerAction::*;
    let mut actions = vec![Action::Open];
    actions.extend(favorite.map(Action::Session));
    actions.extend(history.then_some(Action::History));
    actions.push(Action::Session(SessionMenuOperation::Archive));
    actions.extend([Move, Rename, Copy, Fork, Rewind, Delete].map(|action| Action::Session(SessionMenuOperation::Organize(action))));
    actions
}

const DRAFT_ACTIONS: [Action; 2] = [Action::Open, Action::Session(SessionMenuOperation::DiscardLocalDraft)];

#[derive(Clone, PartialEq, Eq)]
struct Source {
    epoch: u64,
    workspace: String,
    route: String,
    target: ConversationTarget,
}

struct Item { action: Action, focus: FocusHandle, hover: ScalarTransition }

pub(super) struct RowMenu {
    row: Row,
    from_favorites: bool,
    source: Option<Source>,
    project: Option<super::ProjectTarget>,
    history: Option<RowTaskHistory>,
    selection: Option<(u64, ConversationTarget)>,
    anchor: Point<Pixels>,
    restore: Option<FocusHandle>,
    preserve_focus: bool,
    items: Vec<Item>,
}

impl SidebarView {
    fn row_menu_allowed(&mut self, window: &Window, cx: &gpui::App) -> bool {
        self.mounted && !self.panel_open
            && (self.motion.mode() == super::SidebarMode::Sessions || self.motion.destination() == super::SidebarMode::Sessions) && !self.project_dialog_open()
            && self.row_window_presented(window) && !cx.has_active_drag()
    }

    pub(super) fn row_menu_candidate(&self, row: &Row) -> bool {
        self.row_menu_identity(row).is_some() || self.can_sort(row) || self.folder_menu_target(row)
            || matches!(row, Row::Group { key: NodeKey::BackendProject(_) | NodeKey::BackendBranch(_), .. })
    }

    fn folder_menu_target(&self, row: &Row) -> bool {
        matches!(row, Row::Group { key: NodeKey::BackendFolder { .. }, .. })
            && self.tree.draggable(row) && self.tree.target_contains(row, &self.project.query)
    }

    fn row_menu_identity<'a>(&'a self, row: &'a Row) -> Option<(&'a str, &'a str, Option<&'a ConversationTarget>)> {
        let Row::Session { key, .. } = row else { return None; };
        if self.tree.is_archived(key) { return None; }
        let (_, cwd) = self.project.row_owner.as_ref()?;
        let (project, route) = self.tree.session_row_identity(key)?;
        let target = self.tree.catalog_target(key);
        (target.is_some() || route.starts_with(super::tree::DRAFT_PREFIX) && project == cwd.as_str())
            .then_some((project, route, target))
    }

    fn row_menu_source(&self, row: &Row, from_favorites: bool) -> Option<Source> {
        if from_favorites {
            let Row::Session { key, .. } = row else { return None; };
            if !self.favorite_visible(key) { return None; }
        } else if !self.tree.target_contains(row, &self.project.query) { return None; }
        let (project, route, target) = self.row_menu_identity(row)?;
        let (epoch, cwd) = self.project.row_owner.as_ref()?;
        Some(Source { epoch: *epoch, workspace: cwd.clone(), route: route.to_owned(),
            target: target.cloned().unwrap_or_else(|| ConversationTarget::new_session(project.to_owned())) })
    }

    pub(super) fn move_dropped_session(&self, row: &Row, folder: FolderTarget, cx: &mut Context<Self>) {
        let Row::Session { name, .. } = row else { return; };
        let Some(source) = self.row_menu_source(row, false) else { return; };
        cx.emit(SessionMenuIntent { epoch: source.epoch, cwd: source.workspace,
            selection: self.project.row_selected_owner.clone(), route: source.route, target: source.target,
            label: name.to_string(), operation: SessionMenuOperation::Organize(RowOrganizerAction::Move),
            drop_target: Some(folder) });
    }

    pub(super) fn open_row_menu(&mut self, row: &Row, anchor: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.open_menu_at(row, false, anchor, window, cx)
    }

    pub(super) fn open_favorite_menu(&mut self, row: &Row, anchor: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_menu_at(row, true, anchor, window, cx);
    }

    fn open_menu_at(&mut self, row: &Row, from_favorites: bool, anchor: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.project.retire_press();
        if !self.row_menu_allowed(window, cx) { return false; }
        let source = self.row_menu_source(row, from_favorites);
        let mut history = None;
        let mut available = Vec::new();
        let mut background_draft = false;
        if let (Some(source), Row::Session { key, .. }) = (&source, row) {
            if source.target.session_path.is_none() {
                background_draft = self.tree.selected() != Some(key);
                available.extend(DRAFT_ACTIONS);
            } else {
                history = self.project.task_history_available.then(||
                    RootView::row_task_history(&cx.entity(), window, cx, &source.target.cwd, &source.route)).flatten()
                    .filter(|history| history.target == source.target);
                let favorite = source.target.session_path.as_deref().filter(|path| crate::backend_favorites::valid_path(path))
                    .map(|_| SessionMenuOperation::Favorite(!self.is_project_favorite(key)));
                available = actions(favorite, history.is_some());
            }
        }
        let project = self.tree.project_target(row).filter(|_| !from_favorites && self.row_is_action_target(row));
        if let Some(target) = &project { available.extend(target.actions().iter().copied().map(Action::Project)); }
        if !from_favorites && self.folder_menu_target(row) {
            use FolderAction::*;
            available.extend([Create, Rename, Move, Delete].map(Action::Folder));
        }
        if !from_favorites && self.can_sort(row) && self.row_is_action_target(row) {
            available.insert(usize::from(!available.is_empty()), Action::Sort(!self.sorting.enabled));
        }
        if available.is_empty() { return false; }
        let preserve_focus = self.chat_pointer_blocked(window, cx, !background_draft);
        let selection = self.project.row_selected_owner.clone();
        let restore = self.row_menu.take().map_or_else(|| window.focused(cx), |menu| menu.restore);
        let items: Vec<_> = available.into_iter()
            .map(|action| Item { action, focus: cx.focus_handle(), hover: ScalarTransition::new(0.) }).collect();
        if !preserve_focus { window.focus(&items[0].focus, cx); }
        self.session_scroll.cancel();
        self.row_menu = Some(RowMenu { row: row.clone(), from_favorites, source, project, history, selection, anchor, restore, preserve_focus, items });
        cx.notify();
        window.refresh();
        true
    }

    fn dismiss_row_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.row_menu.take() else { return; };
        if menu.items.iter().any(|item| item.focus.is_focused(window)) {
            if let Some(restore) = menu.restore { window.focus(&restore, cx); }
            else { window.blur(cx); }
        }
        cx.notify();
        window.refresh();
    }

    /// Some means the menu owns this key; false lets its focused Button process it.
    pub(crate) fn row_menu_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> Option<bool> {
        let menu = self.row_menu.as_ref()?;
        let index = menu.items.iter().position(|item| item.focus.is_focused(window))?;
        let stroke = &event.keystroke;
        if stroke.modifiers.modified() || stroke.modifiers.function || event.prefer_character_input { return Some(true); }
        let count = menu.items.len();
        match stroke.key.as_str() {
            "escape" | "tab" => self.dismiss_row_menu(window, cx),
            "up" => window.focus(&menu.items[(index + count - 1) % count].focus, cx),
            "down" => window.focus(&menu.items[(index + 1) % count].focus, cx),
            "home" => window.focus(&menu.items[0].focus, cx),
            "end" => window.focus(&menu.items[count - 1].focus, cx),
            "enter" | "space" => return Some(false),
            _ => {}
        }
        Some(true)
    }

    fn activate_row_menu(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let allowed = self.row_menu_allowed(window, cx);
        let captured = self.row_menu.as_ref().filter(|menu|
            allowed && self.menu_source_current(menu)).and_then(|menu|
            Some((menu.items.get(index)?.action, menu.row.clone(), menu.source.clone(), menu.history.clone(), menu.selection.clone())));
        self.dismiss_row_menu(window, cx);
        if let Some((Action::Sort(enabled), row, ..)) = &captured {
            if self.can_sort(row) { self.set_sorting(*enabled, cx); }
            return;
        }
        if let Some((Action::Project(action), row, ..)) = &captured {
            if let Some(target) = self.tree.project_target(row) { cx.emit(super::ProjectIntent { action: *action, target }); }
            return;
        }
        if let Some((Action::Folder(action), Row::Group { key: NodeKey::BackendFolder { cwd, id }, .. }, ..)) = &captured {
            cx.emit(FolderIntent { cwd: cwd.to_string(), id: id.to_string(), action: *action });
            return;
        }
        let Some((action, Row::Session { key, name, .. }, Some(source), history, selection)) = captured else { return; };
        match action {
            Action::Sort(_) | Action::Folder(_) | Action::Project(_) => unreachable!(),
            Action::Open => {
                if self.request_session_chat(&key) { cx.notify(); window.refresh(); }
            }
            Action::History => {
                if history.is_some() && RootView::row_task_history(&cx.entity(), window, cx, &source.target.cwd, &source.route) == history {
                    self.project.task_history = history;
                }
            }
            Action::Session(operation) => {
                cx.emit(SessionMenuIntent { epoch: source.epoch, cwd: source.workspace, selection, route: source.route,
                    target: source.target, label: name.to_string(), operation, drop_target: None });
            }
        }
    }

    fn menu_source_current(&self, menu: &RowMenu) -> bool {
        match &menu.source {
            Some(expected) => self.row_menu_source(&menu.row, menu.from_favorites).as_ref() == Some(expected),
            None if menu.project.is_some() => self.row_is_action_target(&menu.row) && self.tree.project_target(&menu.row) == menu.project,
            None => self.folder_menu_target(&menu.row) || self.can_sort(&menu.row) && self.row_is_action_target(&menu.row),
        }
    }

    pub(crate) fn row_menu_open(&self) -> bool { self.row_menu.is_some() }

    pub(crate) fn row_menu_frame(name: &str, bounds: Bounds<Pixels>, forced: bool, glass: &OverlayGlass) -> Stateful<Div> {
        let frame = div().id("session-row-menu").role(Role::Menu).aria_label(format!("{name}，会话操作"))
            .absolute().left(bounds.left()).top(bounds.top()).w(bounds.size.width).h(bounds.size.height)
            .rounded(px(CORNER)).overflow_hidden()
            // Exclude the underlying editor from the scroll hit test, even
            // during Capture. Consume in Bubble after offering menu items.
            .occlude().on_scroll(|_, _, cx| cx.stop_propagation());
        if forced { frame.bg(rgb(0)).border_1().border_color(rgb(0xffffff)) }
        else { frame.child(overlay_glass_layer(glass, CORNER)) }
    }

    pub(crate) fn row_menu_overlay(&mut self, glass: &OverlayGlass, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        glass.set(None);
        let allowed = self.row_menu_allowed(window, cx);
        let menu = self.row_menu.as_ref()?;
        let size = window.viewport_size();
        let width = px(200.).min(size.width - px(2. * EDGE));
        let count = menu.items.len() as f32;
        let item_height = ((size.height - px(HEADER_HEIGHT + 2. * (EDGE + PADDING))) / count).min(px(ITEM_HEIGHT));
        let height = px(HEADER_HEIGHT + 2. * PADDING) + item_height * count;
        if !allowed || width < px(84.) || item_height < px(18.)
            || (if menu.preserve_focus { window.focused(cx) != menu.restore }
                else { !menu.items.iter().any(|item| item.focus.is_focused(window)) })
            || !self.menu_source_current(menu) {
            self.dismiss_row_menu(window, cx);
            return None;
        }
        let menu = self.row_menu.as_mut()?;
        let name = match &menu.row {
            Row::Session { name, .. } => name.clone(),
            Row::Child { .. } => return None,
            Row::Group { name, .. } => gpui::SharedString::from(name.to_string()),
        };
        let left = popup_axis(menu.anchor.x, width, size.width);
        let top = popup_axis(menu.anchor.y, height, size.height);
        let forced = self.forced_colors;
        let ink = rgb(if forced { 0xffffff } else { 0xe8ded4 });
        let identity = menu.items[0].focus.clone();
        let outside_owner = identity.clone();
        let bounds = Bounds::new(point(left, top), gpui::size(width, height));
        let popup = Self::row_menu_frame(&name, bounds, forced, glass).text_color(ink)
            .on_mouse_down_out(cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                if this.row_menu.as_ref().is_some_and(|menu| menu.items[0].focus == outside_owner) {
                    this.dismiss_row_menu(window, cx);
                }
            }));
        let mut contents = div().relative().flex().flex_col().p(px(PADDING)).child(
            div().h(px(HEADER_HEIGHT)).flex_none().px(px(7.)).text_size(px(12.)).truncate().child(name.clone()));
        let preserve_focus = menu.preserve_focus;
        for (index, item) in menu.items.iter_mut().enumerate() {
            let gain = item.hover.sample(self.now);
            if item.hover.active(self.now) { window.request_animation_frame(); }
            let hover_owner = identity.clone();
            let click_owner = identity.clone();
            let label = item.action.label();
            contents = contents.child(Button::new(("session-row-menu-item", index))
                .when(!preserve_focus, |button| button.track_focus(&item.focus))
                .when(preserve_focus, |button| button.capture_any_mouse_down(|_, window, _| window.prevent_default()))
                .tab_stop(false).role(Role::MenuItem).accessibility_label(label)
                .h(item_height).flex_none().w_full().px(px(7.)).rounded(px(5.)).border_0()
                .justify_start().text_size(px(14.)).text_color(ink).cursor_pointer()
                .when(forced, |b| b.bg(rgba(0xffffff00 | (gain * 84.).round() as u32)))
                .when(!forced && self.reduced && gain > 0., |b| b.underline())
                .when(!forced && !self.reduced && gain > 0., |b| b.relative()
                    .child(crate::controls::content_glass::menu_item(5., gain)))
                .focus_visible(|style| style.underline()).child(label).map(crate::p4_models::panel_style::Projected)
                .on_hover(cx.listener(move |this, over: &bool, window, cx| {
                    let Some(menu) = this.row_menu.as_mut().filter(|menu| menu.items[0].focus == hover_owner) else { return; };
                    this.now = this.clock.advance(this.started.elapsed(), this.running);
                    let duration = if this.reduced || this.forced_colors { 0. } else if *over { 0.16 } else { 0.085 };
                    menu.items[index].hover.retarget(this.now, if *over { 1. } else { 0. }, duration);
                    cx.notify(); window.refresh();
                }))
                .on_click(cx.listener(move |this, event, window, cx| {
                    if primary_activation(event) && this.row_menu.as_ref().is_some_and(|menu| menu.items[0].focus == click_owner) {
                        this.activate_row_menu(index, window, cx);
                    }
                })));
        }
        Some(popup.child(contents).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_browsing_keeps_exact_row_across_registration_refresh() {
        let source = Source { epoch: 7, workspace: "/work".into(), route: "row".into(),
            target: ConversationTarget { cwd: "/work".into(), session_path: Some("/sdk/a.jsonl".into()), session_id: Some("a".into()) } };
        let mut refreshed = source.clone();
        assert!(source == refreshed);
        refreshed.target.session_id = Some("replacement".into());
        assert!(source != refreshed);
        refreshed = source.clone();
        refreshed.epoch += 1;
        assert!(source != refreshed);
    }

    #[test]
    fn context_menu_flips_and_stays_within_small_viewports() {
        assert_eq!(popup_axis(px(60.), px(200.), px(400.)), px(60.));
        assert_eq!(popup_axis(px(390.), px(200.), px(400.)), px(190.));
        assert_eq!(popup_axis(px(-5.), px(200.), px(400.)), px(EDGE));
        assert_eq!(popup_axis(px(100.), px(92.), px(100.)), px(EDGE));
    }

    #[test]
    fn local_draft_menu_only_opens_or_discards() {
        assert_eq!(DRAFT_ACTIONS, [Action::Open, Action::Session(SessionMenuOperation::DiscardLocalDraft)]);
    }

    #[test]
    fn catalog_row_offers_organizer_and_favorite_without_task_history_or_selection() {
        use SessionMenuOperation::*;
        let available = actions(Some(Favorite(true)), false);
        assert!(available.contains(&Action::Session(Favorite(true))));
        assert!(available.contains(&Action::Session(Archive)));
        use RowOrganizerAction::*;
        for action in [Move, Rename, Fork, Copy, Rewind, Delete] {
            assert!(available.contains(&Action::Session(Organize(action))));
        }
        assert!(!available.contains(&Action::History));
    }
}
