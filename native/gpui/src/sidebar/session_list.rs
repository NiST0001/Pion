//! The ordinary session tree and its measured row apertures.
use gpui::{Context, Div, FontWeight, Role, SharedString, Window, div, prelude::*, px, rgb, rgba};
use gpui_base::Button;
use pion_ui::sidebar::{SidebarMode, SidebarPose};

use crate::{glass_window::RootView, theme::WHITE};
use super::project::{Mark, project_icon};

use super::{
    SidebarView,
    session_marker::{DocumentSignal, MARK_BOX},
    session_route,
    tree::{DisplayRow, NodeKey, Row, SessionKey},
};

pub(super) mod card;
mod measured_row;
pub(super) mod row_band;
mod selected_glass;
mod title;
use measured_row::{MeasuredRow, RowAction, RowGlass};
use row_band::RowBand;

pub(super) const HEADER_HEIGHT: f32 = 48.;
const TAIL: f32 = 10.;
const MARK_GAP: f32 = 12.;
const GROUP_MARK_GAP: f32 = 7.;
// Two lines of preview (29 + 14) fit while retaining the 9px corner cuts.
const SESSION_FACE_HEIGHT: f32 = 46.;
pub(super) const SESSION_SLOT: f32 = SESSION_FACE_HEIGHT + 6.;
// Preserve the marker slot and shared action/glass horizontal span.
const SESSION_LEFT_PAD: f32 = 2.;
const SESSION_RIGHT_INSET: f32 = 10.;

fn session_span(width: f32, mark_x: f32) -> (f32, f32) {
    let left = (mark_x - SESSION_LEFT_PAD).max(0.);
    (left, (width - SESSION_RIGHT_INSET - left).max(0.))
}

struct Insets {
    gutter: f32,
    step: f32,
    guide: f32,
    max_depth: usize,
}

impl Insets {
    fn new(width: f32) -> Self {
        let t = ((width - 180.) / (super::WIDE - 180.)).clamp(0., 1.);
        let gutter = 6. + t * 23.;
        let max_depth = if width < 180. { 4 } else { 5 };
        // Reserve title space and keep each level distinct at narrow widths.
        let available_indent = (width - 2. * gutter - MARK_BOX - MARK_GAP - 60.).max(0.);
        Self {
            gutter,
            step: (6. + t * 18.).min(available_indent / max_depth as f32),
            guide: 0.8 + t * 0.8,
            max_depth,
        }
    }

    fn mark_x(&self, depth: usize) -> f32 {
        self.gutter + self.step * depth.min(self.max_depth) as f32
    }
}

pub(super) fn project_left(width: f32) -> f32 {
    super::session_marker::group_left(Insets::new(width).mark_x(0))
}

fn row_height(row: &Row) -> f32 {
    match row {
        Row::Group {
            key: NodeKey::Project(_) | NodeKey::BackendProject(_),
            ..
        } => 44.,
        Row::Group {
            key: NodeKey::Branch(_) | NodeKey::BackendBranch(_),
            ..
        } => 42.,
        Row::Session { .. } | Row::Child { .. } => SESSION_SLOT,
        _ => 40.,
    }
}

fn face_height(row: &Row) -> f32 {
    if matches!(row, Row::Session { .. } | Row::Child { .. }) { SESSION_FACE_HEIGHT } else { row_height(row) }
}

/// Consume each group's aperture from the top, using the occupied heights of
/// its already projected child groups. Only the last revealed row is cropped;
/// every following sibling starts at the exact end of the aperture.
fn occupied_heights(rows: &[DisplayRow]) -> Vec<f32> {
    let mut heights: Vec<_> = rows.iter().map(|r| row_height(&r.row)).collect();
    for (index, row) in rows.iter().enumerate().rev() {
        if let Some(amount) = row.disclosure.filter(|&amount| amount < 1.) {
            let children = &mut heights[index + 1..row.end];
            let mut remaining = amount * children.iter().sum::<f32>();
            for height in children {
                *height = height.min(remaining);
                remaining -= *height;
            }
        }
    }
    heights
}

impl SidebarView {
    pub(crate) fn set_display_preferences(&mut self, preferences: &pion_native_dev::p7_display::Preferences) -> bool {
        if self.display_preferences == *preferences { return false; }
        self.tree.new_session_position = preferences.new_session_position;
        self.display_preferences = preferences.clone();
        true
    }

    pub(super) fn session_row_count(&self) -> usize {
        // The heading occupies motion slot zero on both sides of the flight.
        1 + self.tree.row_count(&self.project.query)
    }

    pub(super) fn session_rows_enabled(&mut self) -> bool {
        !self.panel_open
            && !self.session_marks_blocked
            && self.mounted
            && (self.motion.mode() == SidebarMode::Sessions || self.motion.destination() == SidebarMode::Sessions)
    }

    pub(super) fn select_session_row(&mut self, key: &SessionKey) {
        self.tree.select(key.clone());
    }

    fn session_row_action_enabled(&self, row: &Row, searching: bool) -> bool {
        match row {
            Row::Session { key, .. } => self.tree.session_activation_enabled(key),
            Row::Child { .. } | Row::Group { key: NodeKey::Subagents(_), .. } => true,
            Row::Group { key, .. } => !searching && !(self.tree.status_filter_active() && matches!(key,
                NodeKey::BackendProject(_) | NodeKey::BackendBranch(_) | NodeKey::BackendFolder { .. })),
        }
    }

    pub(super) fn row_is_action_target(&self, row: &Row) -> bool {
        let query = &self.project.query;
        self.session_row_action_enabled(row, !query.is_empty()) && self.tree.target_contains(row, query)
    }

    pub(super) fn retire_invalid_row_press(&mut self) {
        if self.row_press.as_ref().is_some_and(|(row, _)| !self.row_is_action_target(row)) {
            self.row_press = None;
        }
    }

    pub(super) fn render_session_list(
        &mut self,
        width: f32,
        extent: [f32; 2],
        footer_clearance: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let list_enabled = self.session_rows_enabled();
        let enabled = list_enabled && self.row_window_presented(window);
        let oneiron = self.oneiron;
        let forced = self.forced_colors;
        let owner = cx.entity();
        let cards = if oneiron { RootView::session_card_glass(&owner, window, cx) } else { None };
        let selected_glass = if oneiron { None } else { RootView::selected_session_glass(&owner, window, cx) };
        if let Some(glass) = &selected_glass { glass.set(None); }
        let searching = !self.project.query.is_empty();
        let plan = self.tree.row_plan(&self.project.query, window.scale_factor());
        // Also cover organizer/search changes; use the current cached projection.
        if enabled { self.retire_invalid_row_press(); } else { self.row_press = None; }
        let count = 1 + plan.rows().len();
        let pose = |i| self.motion.pose(SidebarMode::Sessions, i, count, extent);
        let color = |ink| rgb(if forced { 0xffffff } else { ink });
        let warm = oneiron && !forced;
        let caption_ink = color(if warm { WHITE } else { 0xb6c8d4 });
        let insets = Insets::new(width);
        let heading_pose = pose(0);
        self.project.begin_tools();
        let heading = if warm { "会话" } else { "项目" };
        let heading_label = div().flex_none().whitespace_nowrap().child(heading);
        #[cfg(test)]
        let heading_label = tests::measure_label(heading_label, tests::Label::Heading);
        let header_enabled = enabled && heading_pose.opacity > 0.;
        let tools = self.render_project_tools(insets.gutter, header_enabled, window, cx);
        let header = div()
                .flex_none()
                .min_h(px(HEADER_HEIGHT)).when(!warm, |d| d.h(px(HEADER_HEIGHT)))
                .w_full()
                .pl(px(insets.gutter))
                .pr(px(insets.gutter))
                .flex()
                .items_center()
                .id("session-list-heading")
                .text_size(px(if warm { 18. } else { 20. }))
                .line_height(gpui::relative(1.))
                .font_weight(if warm { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                .text_color(caption_ink)
                .child(heading_label.id("session-project-title").when(heading_pose.opacity > 0., |title| title.role(Role::Heading).aria_label(heading)));
        // One flight slot for the header and tools, inside the original scroll clip.
        let mut content = div().w_full().flex().flex_col().pb(px(TAIL + footer_clearance)).child(
            div().relative().flex_none().w_full().flex().flex_col()
                .left(px(heading_pose.offset[0])).top(px(heading_pose.offset[1]))
                .opacity(heading_pose.opacity).child(header).child(tools),
        );
        if searching && plan.rows().is_empty() && (!self.tree.is_backend() || self.project.catalog_notice.is_none()) {
            content = content.child(div().px(px(insets.gutter)).py(px(6.))
                .text_size(px(15.)).text_color(caption_ink).child("没有匹配的项目会话"));
        }
        #[cfg(test)]
        let content = tests::measure_header(content);
        content.child(RowBand {
            plan,
            owner,
            motion: self.motion.clone(),
            extent,
            insets,
            width,
            enabled,
            searching,
            glass: if forced { None } else if oneiron { cards.map(RowGlass::Card) }
                else { selected_glass.map(RowGlass::Selected) },
        })
    }

    fn render_measured_row(
        &self,
        band: &RowBand,
        display: &DisplayRow,
        cached: &title::TitleCache,
        pose: SidebarPose,
        height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> MeasuredRow {
        let DisplayRow { row, disclosure, in_target, .. } = display;
        let (disclosure, in_target) = (*disclosure, *in_target);
        let SidebarPose { offset, opacity, .. } = pose;
        let insets = &band.insets;
        let (oneiron, forced) = (self.oneiron, self.forced_colors);
        let warm = oneiron && !forced;
        let color = |ink| rgb(if forced { 0xffffff } else { ink });
        let (id, name, depth, size, weight, ink, mark) = match row {
            Row::Group {
                key, name, depth, ..
            } => {
                let project = if warm {
                    (21., FontWeight::SEMIBOLD, WHITE)
                } else {
                    (28., FontWeight::BOLD, 0xf4f9fc)
                };
                let branch = if warm {
                    (17., FontWeight::MEDIUM, 0xdcdcdc)
                } else {
                    (21., FontWeight::SEMIBOLD, 0xa7d8f9)
                };
                let folder = if warm {
                    (16., FontWeight::NORMAL, 0xbdbdbd)
                } else {
                    (21., FontWeight::NORMAL, 0xc5d0da)
                };
                let (id, (size, weight, ink), mark) = match key {
                    NodeKey::Project(path) => (format!("project:{path}"), project, Mark::Project),
                    NodeKey::BackendProject(project_id) => (format!("backend-project:{project_id}"), project, Mark::Project),
                    NodeKey::Branch(cwd) => (format!("branch:{cwd}"), branch, Mark::Branch),
                    NodeKey::BackendBranch(cwd) => (format!("backend-branch:{cwd}"), branch, Mark::Branch),
                    NodeKey::Subagents(parent) => (format!("subagents:{parent:?}"), folder, Mark::Branch),
                    NodeKey::BackendFolder { cwd, id } => (format!("backend-folder:{}:{cwd}{id}", cwd.len()), folder, Mark::Folder),
                    NodeKey::Folder { cwd, id } => (format!("folder:{}:{cwd}{id}", cwd.len()), folder, Mark::Folder),
                };
                let name = match name {
                    std::borrow::Cow::Borrowed(text) => SharedString::from(*text),
                    std::borrow::Cow::Owned(text) => SharedString::from(text.clone()),
                };
                (id, name, *depth, size, weight, ink, warm.then_some(mark))
            },
            Row::Child { label, depth } => (format!("subagent:{}:{}{}", label.key.backend.len(), label.key.backend, label.key.id),
                label.name.clone(), *depth, 17., FontWeight::MEDIUM, WHITE, None),
            Row::Session { key, name, depth, .. } => {
                let weight = if self.tree.selected() == Some(key) {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                };
                (
                    match key {
                        SessionKey::Backend { project, route } => format!("backend-session:{}:{project}{route}", project.len()),
                        _ => format!("session:{}", session_route(key)),
                    },
                    name.clone(),
                    *depth,
                    21.,
                    weight,
                    0xe7eef4,
                    None,
                )
            }
        };
        let id = SharedString::from(id);
        let mark_x = insets.mark_x(depth);
        let session = matches!(&row, Row::Session { .. } | Row::Child { .. });
        let oneiron_card = oneiron && session;
        let warm_group = mark.is_some();
        let (session_x, session_width) = session_span(band.width, mark_x);
        let (left_pad, right_pad) = if session {
            let left = mark_x - session_x;
            let right = (insets.gutter - SESSION_RIGHT_INSET).max(0.);
            if oneiron_card { (left + 8., right.max(10.)) } else { (left, right) }
        } else {
            (mark_x, insets.gutter)
        };
        // Legacy indentation guides sit outside the shared action/glass span.
        let mut presentation = (session && !oneiron).then(||
            div().relative().w_full().h(px(height)).opacity(opacity));
        let mut available = band.width;
        if let Some((actions, reserve)) = self.group_actions(row, band.width, band.enabled && in_target, cx) {
            available -= reserve;
            presentation = Some(div().w_full().h(px(height)).flex().items_center().justify_end()
                .pr(px(6.)).opacity(opacity).child(actions));
        }
        let mut button = Button::new(id.clone())
            .relative()
            .opacity(opacity)
            .w_full()
            .h(px(height))
            .flex_none()
            .pl(px(left_pad))
            .pr(px(right_pad))
            .gap(px(if oneiron_card { 8. } else if warm_group { GROUP_MARK_GAP } else { MARK_GAP }))
            .justify_start()
            .items_center()
            .when(!oneiron_card || forced || session_width < left_pad + right_pad + 48., |b| b.overflow_hidden())
            .font_weight(weight)
            .text_size(px(size)).line_height(px(size + 8.))
            .text_color(color(ink))
            .focus_visible(move |style| {
                if session && !oneiron_card {
                    style.rounded(px(selected_glass::CORNER)).border_1().border_color(rgb(0xffffff))
                } else {
                    style.border_0().underline()
                }
            })
            .accessibility_label(match &row {
                Row::Session { key, .. } => format!("{name}，{}", key.source()).into(),
                Row::Child { label, .. } => format!("子代理，{name}，{}，只读", label.status).into(),
                _ => name.clone(),
            });
        if !oneiron {
            for level in 0..depth.min(insets.max_depth) {
                let x = insets.mark_x(level) + (MARK_BOX - insets.guide) * 0.5;
                if x + insets.guide > mark_x {
                    break;
                }
                let guide = div().absolute().left(px(x)).top(px(0.)).bottom(px(0.))
                    .w(px(insets.guide))
                    .bg(if forced { rgba(0xffffff99) } else { rgba(0xa8c4d044) });
                if let Some(guides) = presentation.take() {
                    presentation = Some(guides.child(guide));
                } else {
                    button = button.child(guide);
                }
            }
        }
        let (expanded, active, selected) = match &row {
            Row::Group { expanded, .. } => (Some(*expanded), false, false),
            Row::Session { key, .. } => (None, self.tree.selected_child.is_none() && self.tree.selected() == Some(key), self.tree.is_selected(key)),
            Row::Child { label, .. } => {
                let active = self.tree.selected_child.as_ref() == Some(&label.key);
                (None, active, active)
            }
        };
        button = if let Some(expanded) = expanded {
            button.aria_expanded(expanded)
        } else {
            button.selected(selected).aria_selected(selected)
                .when(selected && !active && (forced || !self.ui_lights), |b| b.underline())
        };
        if selected && in_target && forced && !oneiron_card {
            button = button.rounded(px(selected_glass::CORNER)).border_1().border_color(color(0xffffff));
        }
        let (row_glass, cards) = match &band.glass {
            Some(RowGlass::Card(cards)) if session => (None, Some(cards.clone())),
            Some(RowGlass::Selected(glass)) if active && in_target => (Some(glass.clone()), None),
            _ => (None, None),
        };
        let enabled = band.enabled && opacity > 0. && in_target && self.session_row_action_enabled(row, band.searching);
        let action = enabled.then(|| RowAction {
            owner: band.owner.clone(), row: row.clone(), menu: self.row_menu_candidate(row),
        });
        button = self.session_marker_button(button, id, disclosure, session, (selected && in_target).then_some(active),
            session && self.dragging_row(row), enabled, warm_group.then_some(mark_x), cards, band.owner.downgrade(), window, cx);
        let mut document = None;
        if let Row::Session { key, .. } = row
            && let Some((project, route)) = self.tree.session_row_identity(key)
        {
            let target = self.tree.catalog_target(key);
            let path = target.and_then(|t| t.session_path.as_deref());
            let pending = self.has_pending_marker(project, route, path);
            let unread = path.and_then(|p| self.unread.as_ref()?.entries.get(p)).is_some_and(|e|
                e.cwd.as_deref().is_none_or(|cwd| cwd == project)
                && e.session_id.as_deref().is_none_or(|id| target.and_then(|t| t.session_id.as_deref()) == Some(id)));
            let running = !pending && self.tree.is_running(key);
            // Only the highest priority signal owns the icon; retain concurrent accessible labels.
            let mut signals = Vec::new();
            for (on, signal, label) in [
                (pending, DocumentSignal::Pending, "待处理请求"),
                (unread, DocumentSignal::Unread, "未读"),
                (running, DocumentSignal::Running, "运行中"),
            ] {
                if !on { continue; }
                document.get_or_insert(signal);
                signals.push(label);
            }
            if !signals.is_empty() { button = button.accessibility_label(format!("{name}，{}", signals.join("，"))); }
        }
        let density = self.display_preferences.session_preview_density.as_deref();
        let details = match row {
            Row::Session { key, .. } if density.is_some() => self.tree.session_preview_details(key, density),
            _ => None,
        };
        let preview = if session && (details.is_some() || name.contains('\n')) {
            SharedString::from(pion_native_dev::p7_display::preview_with_details(name.as_ref(), density, details.as_deref()))
        } else { name };
        let (title_text, detail_text) = preview.split_once('\n').map_or_else(|| (preview.clone(), None),
            |(title, details)| (SharedString::from(title.to_owned()), Some(details)));
        let label = div().min_w(px(0.)).truncate();
        let label = if session && !title_text.is_empty() { label.child(cached.title(title_text)) }
            else { label.child(title_text) };
        #[cfg(test)]
        let label = match &row {
            Row::Group {
                key: NodeKey::Project(_),
                ..
            } => tests::measure_label(label, tests::Label::Project),
            Row::Group {
                key: NodeKey::Branch("/demo/pion-feature"),
                ..
            } | Row::Session { key: SessionKey::Backend { .. }, .. } => tests::measure_label(label, tests::Label::Title),
            Row::Session { key: SessionKey::Local { cwd: "/demo/pion-feature", .. }, .. } => {
                tests::measure_label(label, tests::Label::FeatureSession)
            }
            _ => label,
        };
        if let Row::Child { label: child, .. } = row {
            let status = match child.status {
                _ if forced => 0xffffff,
                "运行中" | "启动中" => crate::theme::SIGNAL_ORANGE,
                "失败" => 0xff776a,
                _ => 0xc8c4bf,
            };
            button = button.child(label.flex_1()).child(div().flex_none().whitespace_nowrap()
                .text_size(px(14.)).text_color(color(status)).child(child.status));
        } else if session {
            let title = div().flex_1().min_w(px(0.)).flex().flex_col().justify_center().overflow_hidden()
                .child(label)
                .when_some(detail_text, |column, details| column.child(
                    div().min_w(px(0.)).truncate().text_size(px(13.)).line_height(px(16.))
                        .text_color(color(if forced { 0xffffff } else { 0xa8a29b })).child(details.to_owned())
                ));
            button = button.child(self.session_document(document, in_target)).child(title).when(oneiron_card, |button| {
                button.child(super::session_marker::session_card_arrow(forced))
            });
        } else {
            // Let the title keep the space when a deep or narrow row has room for only one mark.
            if let Some(mark) = mark.filter(|_| available - left_pad - right_pad >= 120.) {
                button = button.child(project_icon(mark, true));
            }
            button = button.child(label);
        }
        MeasuredRow {
            button,
            presentation,
            button_x: if session { session_x } else { 0. },
            button_width: Some(if session { session_width } else { available }),
            glass: row_glass,
            action,
            height,
            offset,
            enabled,
        }
    }

    fn activate_measured_row(&mut self, row: &Row, visible: gpui::Bounds<gpui::Pixels>, event: &gpui::ClickEvent,
        window: &mut Window, cx: &mut Context<Self>) {
        if !self.project_activate_row(row, visible, event, window, cx) { return; }
        self.session_scroll.cancel();
        match row {
            Row::Group { key, .. } => {
                let moving = self.tree.disclosures_moving();
                self.sorting.follow_fold();
                self.fold_last = Some(self.now);
                self.tree.toggle_disclosure(key.clone(), self.reduced || self.forced_colors);
                self.persist_fold(key);
                if !moving && self.tree.disclosures_moving() { self.fold_last = None; }
            }
            Row::Child { label, .. } => {
                let mut shared = self.shared.borrow_mut();
                shared.request_chat = None;
                shared.request_child = Some(label.key.clone());
            }
            Row::Session { key, .. } => {
                let extend = event.modifiers().shift;
                if self.tree.is_backend() { self.activate_session(key, extend); }
                else { self.tree.select_row(key.clone(), extend); }
            }
        }
        cx.notify();
        window.refresh();
    }
}

#[cfg(test)]
mod tests;
