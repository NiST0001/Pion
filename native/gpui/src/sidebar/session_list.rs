//! The ordinary session tree and its measured row apertures.
use gpui::{Context, Div, FontWeight, Role, SharedString, Window, div, prelude::*, px, rgb, rgba};
use gpui_base::Button;
use pion_ui::sidebar::{SidebarMode, SidebarPose};

use crate::{glass_window::RootView, theme::{DEEP_BLACK, GRAPHITE, WHITE}};
use super::project::{Mark, project_icon};

use super::{
    SidebarView,
    session_marker::MARK_BOX,
    session_route,
    tree::{DisplayRow, NodeKey, Row, SessionKey},
};

pub(super) mod card;
mod measured_row;
pub(super) mod row_band;
mod selected_glass;
use measured_row::{MeasuredRow, RowAction, RowGlass};
use row_band::RowBand;

const HEADER_HEIGHT: f32 = 48.;
const TAIL: f32 = 10.;
const MARK_GAP: f32 = 12.;
const GROUP_MARK_GAP: f32 = 7.;
const SESSION_FACE_HEIGHT: f32 = 60.;
const SESSION_ROW_GAP: f32 = 10.;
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
    heading_gap: f32,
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
            heading_gap: 5. + t * 8.,
            guide: 0.8 + t * 0.8,
            max_depth,
        }
    }

    fn mark_x(&self, depth: usize) -> f32 {
        self.gutter + self.step * depth.min(self.max_depth) as f32
    }
}

fn row_height(row: &Row) -> f32 {
    match row {
        Row::Group {
            key: NodeKey::Project(_) | NodeKey::BackendProject(_),
            ..
        } => 58.,
        Row::Group {
            key: NodeKey::Branch(_) | NodeKey::BackendBranch(_),
            ..
        } => 52.,
        Row::Session { .. } => SESSION_FACE_HEIGHT + SESSION_ROW_GAP,
        _ => 46.,
    }
}

fn face_height(row: &Row) -> f32 {
    if matches!(row, Row::Session { .. }) { SESSION_FACE_HEIGHT } else { row_height(row) }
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
        let header_enabled = list_enabled && window.is_visible() && window.is_window_active() && heading_pose.opacity > 0.;
        let tools = self.render_project_tools(insets.gutter, header_enabled, window, cx);
        let header = div()
                .flex_none()
                .min_h(px(HEADER_HEIGHT)).when(!warm, |d| d.h(px(HEADER_HEIGHT)))
                .w_full()
                .pl(px(insets.gutter))
                .pr(px(insets.gutter))
                .flex()
                .items_center()
                .gap(px(if warm { insets.heading_gap.min(6.) } else { insets.heading_gap }))
                .id("session-list-heading")
                .text_size(px(if warm { 18. } else { 20. }))
                .line_height(gpui::relative(1.))
                .font_weight(if warm { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                .text_color(caption_ink)
                .child(heading_label.id("session-project-title").when(heading_pose.opacity > 0., |title| title.role(Role::Heading).aria_label(heading)))
                .child(div().flex_1())
                .child(self.project_header_actions(header_enabled, cx));
        self.project.finish_tools();
        // One flight slot for the header and tools, inside the original scroll clip.
        let mut content = div().w_full().flex().flex_col().pb(px(TAIL)).child(
            div().relative().flex_none().w_full().flex().flex_col()
                .left(px(heading_pose.offset[0])).top(px(heading_pose.offset[1]))
                .opacity(heading_pose.opacity).child(header).child(tools),
        );
        if searching && plan.rows().is_empty() && (!self.tree.is_backend() || self.project.catalog_notice.is_none()) {
            content = content.child(div().px(px(insets.gutter)).py(px(6.))
                .text_size(px(13.)).text_color(caption_ink).child("没有匹配的项目会话"));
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
        pose: SidebarPose,
        height: f32,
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
                    NodeKey::BackendFolder { cwd, id } => (format!("backend-folder:{}:{cwd}{id}", cwd.len()), folder, Mark::Folder),
                    NodeKey::Folder { cwd, id } => (format!("folder:{}:{cwd}{id}", cwd.len()), folder, Mark::Folder),
                };
                let name = match name {
                    std::borrow::Cow::Borrowed(text) => SharedString::from(*text),
                    std::borrow::Cow::Owned(text) => SharedString::from(text.clone()),
                };
                (id, name, *depth, size, weight, ink, warm.then_some(mark))
            },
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
        let session = matches!(&row, Row::Session { .. });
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
            .overflow_hidden()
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
                _ => name.clone(),
            });
        if let Some(kind @ (Mark::Project | Mark::Branch)) = mark {
            let (tone, strength, inset) = if matches!(kind, Mark::Project) {
                (GRAPHITE, 0.56, 9.)
            } else { (DEEP_BLACK, 0.26, 8.) };
            let shade = rgb(tone).opacity(strength * (0.65 + 0.35 * disclosure.unwrap_or(0.)));
            button = button.child(div().absolute().left(px((mark_x - 4.).max(0.))).right(px(right_pad))
                .top(px(inset)).bottom(px(inset)).rounded(px(9.))
                .bg(gpui::linear_gradient(90., gpui::linear_color_stop(shade, 0.),
                    gpui::linear_color_stop(shade.opacity(0.), 1.))));
        }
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
        let (expanded, selected) = match &row {
            Row::Group { expanded, .. } => (Some(*expanded), false),
            Row::Session { key, .. } => (None, self.tree.selected() == Some(key)),
        };
        button = if let Some(expanded) = expanded {
            button.aria_expanded(expanded)
        } else {
            button.selected(selected).aria_selected(selected)
        };
        if selected && in_target && forced && !oneiron_card {
            button = button.rounded(px(selected_glass::CORNER)).border_1().border_color(color(0xffffff));
        }
        let row_glass = band.glass.as_ref().filter(|glass| match glass {
            RowGlass::Card(_) => session,
            RowGlass::Selected(_) => selected && in_target,
        }).cloned();
        let enabled = band.enabled && opacity > 0. && in_target && self.session_row_action_enabled(row, band.searching);
        let action = enabled.then(|| RowAction {
            owner: band.owner.clone(), row: row.clone(), menu: self.row_menu_candidate(row),
        });
        button = self.session_marker_button(button, id, disclosure, session, selected && in_target,
            enabled, warm_group.then_some(mark_x), band.owner.downgrade());
        let pending = matches!(row, Row::Session { key: key @ SessionKey::Backend { project, route }, .. }
            if self.has_pending_marker(project, route, self.tree.display_path(key)));
        if pending {
            button = button.accessibility_label(format!("{name}，有待处理请求"));
        }
        let density = self.display_preferences.session_preview_density.as_deref();
        let details = match row {
            Row::Session { key, .. } if density.is_some() => self.tree.session_preview_details(key, density),
            _ => None,
        };
        let preview = if session {
            pion_native_dev::p7_display::preview_with_details(name.as_ref(), density, details.as_deref())
        } else { name.to_string() };
        let (title_text, detail_text) = preview.split_once('\n').map_or((preview.as_str(), None), |(title, details)| (title, Some(details)));
        let label = div().min_w(px(0.)).truncate().child(title_text.to_owned());
        #[cfg(test)]
        let label = match &row {
            Row::Group {
                key: NodeKey::Project(_),
                ..
            } => tests::measure_label(label, tests::Label::Project),
            Row::Group {
                key: NodeKey::Branch("/demo/pion-feature"),
                ..
            } => tests::measure_label(label, tests::Label::Branch),
            Row::Session { key: SessionKey::Local { cwd: "/demo/pion-feature", .. }, .. } => {
                tests::measure_label(label, tests::Label::FeatureSession)
            }
            _ => label,
        };
        if session {
            let title = div().flex_1().min_w(px(0.))
                .flex().items_center().gap(px(MARK_GAP))
                .overflow_hidden()
                .when(pending, |title| title.child(
                    div().size(px(6.)).flex_none().rounded_full().bg(color(0x7acfff)),
                ))
                .child(label);
            let title = div().flex_1().min_w(px(0.)).flex().flex_col().justify_center().overflow_hidden()
                .child(title)
                .when_some(detail_text, |column, details| column.child(
                    div().min_w(px(0.)).truncate().text_size(px(11.)).line_height(px(14.))
                        .text_color(color(if forced { 0xffffff } else { 0xa8a29b })).child(details.to_owned())
                ));
            button = button.child(title).when(oneiron_card, |button| {
                button.child(super::session_marker::session_card_arrow(forced))
            });
        } else {
            // Let the title keep the space when a deep or narrow row has room for only one mark.
            if let Some(mark) = mark.filter(|_| band.width - left_pad - right_pad >= 120.) {
                button = button.child(project_icon(mark, true));
            }
            button = button.child(label);
        }
        MeasuredRow {
            button,
            presentation,
            button_x: if session { session_x } else { 0. },
            button_width: session.then_some(session_width),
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
                self.tree.toggle_disclosure(key.clone(), self.reduced || self.forced_colors);
                if !moving && self.tree.disclosures_moving() { self.fold_last = None; }
            }
            Row::Session { key, .. } => {
                if self.tree.is_backend() { self.request_session_chat(key); }
                else { self.select_session_row(key); }
            }
        }
        cx.notify();
        window.refresh();
    }
}

#[cfg(test)]
mod tests {
    use super::super::FooterLayout;
    use super::*;
    use gpui::{App, Bounds, Global, Pixels, TextOverflow, WhiteSpace};

    #[derive(Default)]
    struct Measurements {
        rows: Vec<Bounds<Pixels>>,
        header: Pixels,
        clip: Bounds<Pixels>,
        built: Vec<SessionKey>,
        candidates: usize,
        record_slots: bool,
        heading_size: Pixels,
        project_size: Pixels,
        title_size: Pixels,
        title_clip_width: Pixels,
        title_left: Pixels,
        title_width: Pixels,
        title_truncates: bool,
        feature_font: Pixels,
        feature_clip: Bounds<Pixels>,
    }
    impl Global for Measurements {}

    pub(super) fn measure_header(content: Div) -> Div {
        content.on_children_prepainted(|children, _, cx| {
            if cx.has_global::<Measurements>() {
                cx.global_mut::<Measurements>().header = children[0].size.height;
            }
        })
    }

    pub(super) fn measure_slots(rows: impl Iterator<Item = Bounds<Pixels>>, clip: Bounds<Pixels>, cx: &mut App) {
        if cx.has_global::<Measurements>() {
            let m = cx.global_mut::<Measurements>();
            m.built.clear();
            m.candidates = 0;
            if m.record_slots { m.rows = rows.collect(); }
            m.clip = clip;
        }
    }

    pub(super) fn record_candidates(count: usize, cx: &mut App) {
        if cx.has_global::<Measurements>() { cx.global_mut::<Measurements>().candidates = count; }
    }

    pub(super) fn record_row(row: &Row, cx: &mut App) {
        if let Row::Session { key, .. } = row && cx.has_global::<Measurements>() {
            cx.global_mut::<Measurements>().built.push(key.clone());
        }
    }

    pub(super) enum Label {
        Heading,
        Project,
        Branch,
        FeatureSession,
    }

    pub(super) fn measure_label(label: Div, kind: Label) -> Div {
        label.on_children_prepainted(move |children, window, cx| {
            if !cx.has_global::<Measurements>() {
                return;
            }
            let m = cx.global_mut::<Measurements>();
            let style = window.text_style();
            let size = style.font_size.to_pixels(window.rem_size());
            match kind {
                Label::FeatureSession => {
                    m.feature_font = size;
                    m.feature_clip = window.content_mask().bounds;
                }
                Label::Heading => m.heading_size = size,
                Label::Project => m.project_size = size,
                Label::Branch => {
                    m.title_size = size;
                    let clip = window.content_mask().bounds;
                    m.title_clip_width = clip.size.width;
                    m.title_left = clip.left();
                    m.title_width = children[0].size.width;
                    m.title_truncates = matches!(style.white_space, WhiteSpace::Nowrap)
                        && matches!(style.text_overflow, Some(TextOverflow::Truncate(_)));
                }
            }
        })
    }

    #[test]
    fn session_span_includes_title_and_preserves_marker_position_at_every_depth() {
        for width in [117., 179., 180., 280., 416.] {
            let insets = Insets::new(width);
            for depth in 0..=insets.max_depth {
                let marker = insets.mark_x(depth);
                let (left, span) = session_span(width, marker);
                assert!((marker - left - SESSION_LEFT_PAD).abs() < 0.001);
                assert!((left + span - (width - 10.)).abs() < 0.001);
                assert_eq!(left + (marker - left), marker);
                let title_width = span - (marker - left) - MARK_BOX - MARK_GAP
                    - (insets.gutter - SESSION_RIGHT_INSET).max(0.);
                assert!(title_width >= 55.99);
            }
        }
    }

    #[test]
    fn session_slots_reserve_real_gap_without_changing_group_faces() {
        let mut tree = super::super::tree::Tree::demo();
        let rows = tree.display_rows();
        for row in &rows {
            if matches!(&row.row, Row::Session { .. }) {
                assert_eq!(face_height(&row.row), 60.);
                assert_eq!(row_height(&row.row), 70.);
                assert_eq!(row_height(&row.row) - face_height(&row.row), 10.);
            } else {
                assert_eq!(row_height(&row.row), face_height(&row.row));
            }
        }
        tree.toggle_disclosure(NodeKey::Branch("/demo/pion-feature"), false);
        tree.advance_disclosures(0.0675, false);
        let rows = tree.display_rows();
        let heights = occupied_heights(&rows);
        assert!(rows.iter().zip(heights).any(|(row, height)|
            matches!(&row.row, Row::Session { key: SessionKey::Local { cwd: "/demo/pion-feature", .. }, .. })
                && (height - 35.).abs() < 0.001));
    }

    #[test]
    fn catalog_notice_preserves_selection_without_triggering_a_refresh() {
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            cx.open_window(gpui::WindowOptions::default(), |window, cx| cx.new(|cx| {
                let mut view = SidebarView::new(window, cx, Default::default(), false);
                let path = "/fixture/project/session.jsonl";
                view.set_backend_sessions("/fixture/project", vec![(path.into(), "已保存".into())]);
                assert!(view.select_backend_route(Some(path)));
                assert!(view.sync_project_catalog_notice(Some("正在读取…"), false));
                assert!(!view.sync_project_catalog_notice(Some("正在读取…"), false));
                assert!(view.sync_project_catalog_notice(Some("已保留上次结果"), true));
                assert!(view.sync_project_catalog_notice(None, true));
                assert!(!view.take_project_catalog_refresh());
                assert_eq!(view.active_session().as_deref(), Some(path));
                view
            })).unwrap();
            cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
        });
    }

    #[test]
    fn deep_rows_keep_title_space_at_rail_width() {
        for width in [117., 179., 180., 280., 416.] {
            let insets = Insets::new(width);
            assert!(insets.mark_x(0) >= 6.);
            assert!(insets.mark_x(4) > insets.mark_x(3));
            let title_room = width - insets.mark_x(usize::MAX) - MARK_BOX - insets.gutter;
            assert!(title_room - MARK_GAP >= 59.99);
            assert!(title_room - GROUP_MARK_GAP >= 64.99);
        }
    }

    #[test]
    fn settled_session_list_clips_and_scrolls_above_the_measured_footer() {
        use super::super::SidebarState;
        use gpui::{WindowBounds, WindowOptions, point, size};

        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            let mut compact_title_width = None;
            for (w, h, forced, partial) in [
                (390., 240., true, false),
                (390., 800., true, false),
                (1000., 800., false, false),
                (390., 499. + super::super::project::INITIAL_HEIGHT, false, true),
                (1000., 800., false, true),
            ] {
                cx.set_global(Measurements { record_slots: true, ..Default::default() });
                let shared: SidebarState = Default::default();
                let options = WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(gpui::bounds(
                        point(px(0.), px(0.)),
                        size(px(w), px(h)),
                    ))),
                    ..Default::default()
                };
                let handle = cx
                    .open_window(options, |win, cx| {
                        cx.new(|cx| {
                            let mut view = SidebarView::new(win, cx, shared.clone(), forced);
                            view.start_in_sessions();
                            view.advance(win, true, false, false, cx);
                            if partial {
                                view.tree.toggle_disclosure(
                                    NodeKey::Branch("/demo/pion-feature"),
                                    false,
                                );
                                // Half of the 135 ms opening travel: a 35 px session-slot aperture.
                                view.tree.advance_disclosures(0.0675, false);
                            }
                            view
                        })
                    })
                    .unwrap();
                let view = handle.read(cx).unwrap();
                assert_eq!(view.preview_chat_route(), (false, String::new())); // No implied row selection.
                let scroll = view.session_scroll.native().bounds();
                let layout = FooterLayout::new(h);
                assert!((scroll.top().as_f32() - layout.content_top).abs() <= 1.);
                assert!((scroll.bottom().as_f32() - layout.content_bottom).abs() <= 1.);
                assert_eq!(
                    scroll.size.width.as_f32(),
                    (w - 250.).min(super::super::WIDE)
                );
                // Headless GPUI prepaints real bounds even though it emits no light.
                let m = cx.global::<Measurements>();
                let tools_height = super::super::project::INITIAL_HEIGHT;
                // The collapsed folder is still a 46px group; only actual sessions grow.
                assert_eq!(m.header, px(48. + tools_height));
                let mut expected = vec![px(58.), px(52.), px(46.), px(70.), px(52.)];
                if partial {
                    expected.push(px(35.));
                    assert_eq!(m.feature_font, px(21.));
                    assert!(m.feature_clip.size.height > px(0.));
                    let expected_bottom = (scroll.top() + px(361. + tools_height)).min(scroll.bottom());
                    assert!((m.feature_clip.bottom() - expected_bottom).as_f32().abs() <= 1.);
                }
                assert_eq!(
                    m.rows.iter().map(|b| b.size.height).collect::<Vec<_>>(),
                    expected
                );
                assert_eq!(m.heading_size, px(20.));
                // Occupied row slots remain measured across the whole scroll
                // extent; labels are prepainted only inside the actual clip.
                let row_visible = |index: usize| {
                    let visible = m.rows[index].intersect(&scroll);
                    visible.size.width > px(0.) && visible.size.height > px(0.)
                };
                assert_eq!(m.project_size, px(if row_visible(0) { 28. } else { 0. }));
                assert_eq!(m.title_size, px(if row_visible(1) { 21. } else { 0. }));
                assert!((m.clip.top() - scroll.top()).as_f32().abs() <= 1.);
                assert!((m.clip.bottom() - scroll.bottom()).as_f32().abs() <= 1.);
                let max = view.session_scroll.native().max_offset().y.as_f32();
                let content_height = tools_height + if partial { 371. } else { 336. };
                assert!((max - (content_height - scroll.size.height.as_f32()).max(0.)).abs() <= 1.);
                if h == 800. {
                    assert!(m.title_truncates);
                    if forced {
                        let left = (m.title_left - scroll.left()).as_f32();
                        assert!((43.25..=45.).contains(&left));
                        assert!(m.title_clip_width >= px(60.));
                        assert!(m.title_width <= m.title_clip_width + px(1.));
                        compact_title_width = Some(m.title_clip_width);
                    } else {
                        assert!((m.title_left - scroll.left() - px(85.)).as_f32().abs() <= 1.);
                        assert!(m.title_width > compact_title_width.unwrap());
                    }
                }

                handle
                    .update(cx, |view, _, _| {
                        if partial {
                            view.tree.advance_disclosures(0., true);
                        } else {
                            view.tree.toggle(NodeKey::Branch("/demo/pion-feature"));
                        }
                        let key = view
                            .tree
                            .rows()
                            .into_iter()
                            .find_map(|row| match row {
                                Row::Session { key: key @ SessionKey::Local { cwd: "/demo/pion-feature", .. }, .. } => {
                                    Some(key)
                                }
                                _ => None,
                            })
                            .unwrap();
                        view.select_session_row(&key);
                        let project = NodeKey::Project("/demo/pion");
                        view.tree.toggle(project.clone());
                        assert_eq!(view.session_row_count(), 2);
                        assert_eq!(
                            view.preview_chat_route(),
                            (false, "18:/demo/pion-feature/demo/sessions/sidebar".into())
                        );
                        view.tree.toggle(project);
                        assert_eq!(view.tree.selected(), Some(&key));
                        assert!(view.tree.rows().iter().any(|row| matches!(row,
                        Row::Session { key: visible, .. } if visible == &key)));
                    })
                    .unwrap();
            }
            cx.to_async()
                .spawn(async |cx| {
                    cx.update(|cx| cx.quit());
                })
                .detach();
        });
    }

    #[test]
    fn expanded_catalog_builds_only_visible_rows_and_reuses_projection_on_scroll() {
        use super::super::benchmark::catalog;
        use gpui::{WindowBounds, WindowOptions, point, size};
        const COUNT: usize = 1024;
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            cx.set_global(Measurements { record_slots: true, ..Default::default() });
            let handle = cx.open_window(WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(gpui::bounds(point(px(0.), px(0.)), size(px(1000.), px(800.))))),
                ..Default::default()
            }, |win, cx| cx.new(|cx| {
                let mut view = SidebarView::new(win, cx, Default::default(), false);
                view.start_in_sessions();
                view.set_shell_style(true, 0., cx);
                view.set_backend_sessions("/fixture", catalog(COUNT));
                view.select_backend_route(Some("/fixture/session-0002"));
                view
            })).unwrap();
            let view = handle.read(cx).unwrap();
            let plan = view.tree.row_plan("", 1.);
            assert_eq!(view.session_row_count(), COUNT + 2);
            let scroll = view.session_scroll.native();
            let max = scroll.max_offset().y;
            assert!(max > px(70_000.));
            for y in [px(0.), max / 2., max, px(0.)] {
                scroll.set_offset(point(px(0.), -y));
                cx.update_window(handle.into(), |_, win, cx| {
                    win.refresh();
                    win.draw(cx).clear(cx);
                }).unwrap();
                let view = handle.read(cx).unwrap();
                assert!(std::rc::Rc::ptr_eq(&view.tree.row_plan("", 1.), &plan));
                assert_eq!(view.active_session().as_deref(), Some("/fixture/session-0002"));
                let m = cx.global::<Measurements>();
                assert!(m.candidates <= 12, "{} candidates for {COUNT} sessions", m.candidates);
                assert_eq!(m.rows.len(), COUNT + 1);
                let expected: Vec<_> = m.rows[1..].iter().enumerate().filter(|(_, slot)|
                    slot.top() < m.clip.bottom() && slot.top() + px(60.) > m.clip.top())
                    .map(|(i, _)| format!("/fixture/session-{i:04}")).collect();
                assert!(!expected.is_empty());
                assert_eq!(m.built.iter().map(session_route).collect::<Vec<_>>(), expected);
                if y == max { assert_eq!(expected.last().unwrap(), "/fixture/session-1023"); }
            }
            cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
        });
    }

    #[test]
    fn ordinary_selection_and_equal_directory_receipts_keep_scrolled_row_geometry() {
        use crate::project_catalog::{CatalogBranch, CatalogProject, CatalogSession, ProjectCatalog};
        use gpui::{WindowBounds, WindowOptions, point, size};
        use pion_native_dev::conversation_state::ConversationTarget;
        use std::{collections::BTreeMap, rc::Rc};
        use super::super::organizer::{OrganizerFolder, OrganizerLayout, OrganizerPlacement, SidebarOrganizerProjection};
        const CWD: &str = "/fixture/worktree";
        let path = |i| format!("/fixture/saved/{i}.jsonl");
        let route = move |i| format!("session:{}\0sdk-{i}", path(i));
        let rows = move || (0..32).map(|i| (route(i), format!("Saved {i}"))).collect();
        let mut catalog = ProjectCatalog { projects: vec![CatalogProject { cwd: CWD.into(), name: "Project".into(),
            topology_unavailable: false, branches: vec![CatalogBranch { cwd: CWD.into(), name: "main".into(),
                unavailable: false, sessions: (0..32).map(|i| CatalogSession {
                    target: ConversationTarget { cwd: CWD.into(), session_path: Some(path(i)), session_id: Some(format!("sdk-{i}")) },
                    label: format!("Saved {i}"), mtime: None, tokens: None,
                }).collect() }] }] };
        let org = SidebarOrganizerProjection { epoch: 1, cwd: CWD.into(), revision: 1, archived_paths: Default::default(),
            layout: OrganizerLayout { folders: vec![OrganizerFolder { id: "folder".into(), name: "Folder".into(),
                parent: None, collapsed: false, order: Some(0) }], placements: [(path(0), OrganizerPlacement {
                    folder: Some("folder".into()), order: None,
                })].into() } };
        let folder = NodeKey::BackendFolder { cwd: Rc::from(CWD), id: Rc::from("folder") };
        let organizations = BTreeMap::from([(CWD.to_owned(), org.clone())]);
        gpui_platform::headless().run(move |cx| {
            gpui_base::init(cx);
            cx.set_global(Measurements { record_slots: true, ..Default::default() });
            let handle = cx.open_window(WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(gpui::bounds(point(px(0.), px(0.)), size(px(1000.), px(800.))))),
                ..Default::default()
            }, |win, cx| cx.new(|cx| {
                let mut view = SidebarView::new(win, cx, Default::default(), false);
                view.start_in_sessions();
                view.set_shell_style(true, 0., cx);
                view.set_backend_sessions(CWD, rows());
                view.set_backend_sessions_listed(CWD, true);
                view.set_project_catalog(&catalog, &organizations);
                view.set_organizer_owner(1, CWD, true);
                view.project_organizer(org.clone());
                view.tree.toggle(folder.clone()); // keep a manual fold, distinct from persisted open
                view.select_backend_route(Some(&route(1)));
                view
            })).unwrap();
            let draw = |cx: &mut App| {
                cx.update_window(handle.into(), |_, win, cx| { win.refresh(); win.draw(cx).clear(cx); }).unwrap();
            };
            let scroll = handle.read(cx).unwrap().session_scroll.native();
            let offset = point(px(0.), -scroll.max_offset().y);
            assert!(offset.y < px(0.));
            scroll.set_offset(offset);
            draw(cx);
            let view = handle.read(cx).unwrap();
            let plan = view.tree.row_plan("", 1.);
            let key = cx.global::<Measurements>().built.last().unwrap().clone();
            let before = cx.global::<Measurements>().rows.clone();
            let visible = cx.global::<Measurements>().built.clone();
            handle.update(cx, |view, _, cx| {
                view.select_session_row(&key);
                view.set_organizer_owner(1, CWD, false); // local selection awaiting ACK
                cx.notify();
            }).unwrap();
            draw(cx);
            assert_eq!(scroll.offset(), offset);
            assert_eq!(cx.global::<Measurements>().rows, before);
            assert!(Rc::ptr_eq(&handle.read(cx).unwrap().tree.row_plan("", 1.), &plan));

            handle.update(cx, |view, _, cx| {
                view.set_backend_sessions(CWD, rows());
                view.set_project_catalog(&catalog.clone(), &organizations);
                view.set_organizer_owner(1, CWD, true);
                view.project_organizer(SidebarOrganizerProjection { revision: 2, ..org });
                cx.notify();
            }).unwrap();
            draw(cx);
            let view = handle.read(cx).unwrap();
            assert_eq!(view.active_session().as_deref(), Some(route(31).as_str()));
            assert_eq!(view.tree.selected(), Some(&key));
            assert_eq!(scroll.offset(), offset);
            assert_eq!(cx.global::<Measurements>().rows, before);
            assert_eq!(cx.global::<Measurements>().built, visible);
            assert!(Rc::ptr_eq(&view.tree.row_plan("", 1.), &plan));
            assert!(view.tree.rows().iter().any(|row| matches!(row, Row::Group { key, expanded: false, .. } if key == &folder)));

            // A changed branch in the same directory still gets adopted.
            catalog.projects[0].branches[0].name = "renamed".into();
            handle.update(cx, |view, _, cx| { view.set_project_catalog(&catalog, &organizations); cx.notify(); }).unwrap();
            draw(cx);
            assert!(handle.read(cx).unwrap().tree.rows().iter().any(|row| matches!(row,
                Row::Group { name, .. } if &**name == "renamed")));
            cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
        });
    }

    #[test]
    fn mouse_routes_surviving_and_partly_revealed_rows_but_rejects_a_hidden_or_replaced_press() {
        use super::super::{organizer::{OrganizerFolder, OrganizerLayout, OrganizerPlacement, SidebarOrganizerProjection}, tree::SessionFilter};
        use crate::project_catalog::{CatalogBranch, CatalogProject, ProjectCatalog};
        use gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput,
            WindowBounds, WindowOptions, point, size};
        const CWD: &str = "/fixture/worktree";
        const ROUTE: &str = "session:/fixture/saved.jsonl\0sdk";
        let rows = || vec![(ROUTE.into(), "Saved".into())];
        let mut catalog = ProjectCatalog { projects: vec![CatalogProject {
            cwd: CWD.into(), name: "Project".into(), topology_unavailable: false,
            branches: vec![CatalogBranch { cwd: CWD.into(), name: "main".into(),
                unavailable: false, sessions: Vec::new() }],
        }] };
        gpui_platform::headless().run(move |cx| {
            gpui_base::init(cx);
            cx.set_global(Measurements { record_slots: true, ..Default::default() });
            let handle = cx.open_window(WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(gpui::bounds(point(px(0.), px(0.)), size(px(1000.), px(800.))))),
                ..Default::default()
            }, |win, cx| cx.new(|cx| {
                let mut view = SidebarView::new(win, cx, Default::default(), false);
                view.start_in_sessions();
                view.project.headless_row_actions = true;
                view.set_backend_sessions(CWD, rows());
                view.set_backend_sessions_listed(CWD, true);
                view.set_project_catalog(&catalog, &Default::default());
                view
            })).unwrap();
            let draw = |cx: &mut App| cx.update_window(handle.into(), |_, win, cx| {
                win.refresh();
                win.draw(cx).clear(cx);
            }).unwrap();
            let mouse = |cx: &mut App, position, down| cx.update_window(handle.into(), |_, win, cx| {
                win.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }), cx);
                win.dispatch_event(if down {
                    PlatformInput::MouseDown(MouseDownEvent { position, button: MouseButton::Left, click_count: 1, ..Default::default() })
                } else {
                    PlatformInput::MouseUp(MouseUpEvent { position, button: MouseButton::Left, click_count: 1, ..Default::default() })
                }, cx);
            }).unwrap();
            let slot = |cx: &App| cx.global::<Measurements>().rows[2];
            let clear_selection = |cx: &mut App| handle.update(cx, |view, _, cx| {
                view.select_backend_route(None);
                view.shared.borrow_mut().request_chat = None;
                cx.notify();
            }).unwrap();
            let assert_route = |cx: &App, expected| {
                let view = handle.read(cx).unwrap();
                assert_eq!(view.active_session().as_deref(), expected);
                assert_eq!(view.shared.borrow().request_chat.as_ref().and_then(|request| request.route.as_deref()), expected);
            };

            for (filter, running, title) in [(SessionFilter::Idle, false, "Idle rename"),
                (SessionFilter::Running, true, "Running rename")] {
                handle.update(cx, |view, _, cx| {
                    view.tree.set_filter(filter);
                    view.project_session_facts(CWD, [(ROUTE.into(), Some(running), None, None)]);
                    cx.notify();
                }).unwrap();
                draw(cx);
                let row = slot(cx);
                let press = point(row.center().x, row.top() + px(15.));
                mouse(cx, press, true);
                handle.update(cx, |view, _, cx| {
                    assert!(!view.set_project_catalog(&catalog.clone(), &Default::default()));
                    catalog.projects[0].branches[0].name = title.into();
                    assert!(view.set_project_catalog(&catalog, &Default::default()));
                    view.set_backend_sessions(CWD, vec![(ROUTE.into(), title.into())]);
                    assert!(view.project_session_facts(CWD, [(ROUTE.into(), Some(running), None, Some(10))]));
                    view.set_backend_interactive(false);
                    cx.notify();
                }).unwrap();
                draw(cx);
                mouse(cx, press, false);
                assert_route(cx, Some(ROUTE));
                clear_selection(cx);
            }

            handle.update(cx, |view, _, cx| { view.tree.set_filter(SessionFilter::All); cx.notify(); }).unwrap();
            draw(cx);
            let row = slot(cx);
            // This point was on the full face but will be clipped at release.
            mouse(cx, point(row.center().x, row.top() + px(50.)), true);
            let branch = NodeKey::BackendBranch(CWD.into());
            handle.update(cx, |view, _, cx| {
                view.tree.toggle_disclosure(branch.clone(), true);
                view.tree.toggle_disclosure(branch, false);
                view.tree.advance_disclosures(0.0675, false);
                cx.notify();
            }).unwrap();
            draw(cx);
            let row = slot(cx);
            assert_eq!(row.size.height, px(35.));
            mouse(cx, row.center(), false);
            assert_route(cx, None);
            let outside = point(row.center().x, row.bottom() + px(5.));
            mouse(cx, outside, true);
            mouse(cx, outside, false);
            assert_route(cx, None);
            mouse(cx, row.center(), true);
            mouse(cx, row.center(), false);
            assert_route(cx, Some(ROUTE));

            clear_selection(cx);
            handle.update(cx, |view, _, cx| { view.tree.advance_disclosures(0., true); cx.notify(); }).unwrap();
            draw(cx);
            let press = slot(cx).center();
            for replacement in [Vec::new(), vec![("session:/fixture/saved.jsonl\0new-id".into(), "Saved".into())]] {
                mouse(cx, press, true);
                handle.update(cx, |view, _, cx| {
                    // Consume real removal or ID replacement before the same key reappears.
                    view.set_backend_sessions(CWD, replacement);
                    view.set_backend_sessions(CWD, rows());
                    cx.notify();
                }).unwrap();
                draw(cx);
                mouse(cx, press, false);
                assert_route(cx, None);
            }

            const PATH: &str = "/fixture/saved.jsonl";
            const ROOT_ROUTE: &str = "session:/fixture/root.jsonl\0root";
            let mut organizer = SidebarOrganizerProjection { epoch: 1, cwd: CWD.into(), revision: 1,
                archived_paths: Default::default(), layout: OrganizerLayout {
                    folders: vec![OrganizerFolder { id: "folder".into(), name: "Folder".into(), parent: None,
                        collapsed: false, order: None }],
                    placements: [(PATH.into(), OrganizerPlacement { folder: Some("folder".into()), order: None })].into(),
                } };
            handle.update(cx, |view, _, cx| {
                view.set_backend_sessions(CWD, vec![(ROOT_ROUTE.into(), "Root row".into()), (ROUTE.into(), "Saved".into())]);
                view.set_organizer_owner(1, CWD, true);
                view.set_organizer_routes(CWD, [(ROUTE.into(), PATH.into())]);
                assert!(view.project_organizer(organizer.clone()));
                cx.notify();
            }).unwrap();
            draw(cx);
            for (index, expected) in [(4, None), (2, Some(ROOT_ROUTE))] {
                let press = cx.global::<Measurements>().rows[index].center();
                mouse(cx, press, true);
                handle.update(cx, |view, _, cx| {
                    assert!(view.row_press.is_some());
                    // No frame between closing and reopening the folder.
                    for collapsed in [true, false] {
                        organizer.revision += 1;
                        organizer.layout.folders[0].collapsed = collapsed;
                        assert!(view.project_organizer(organizer.clone()));
                        assert_eq!(view.row_press.is_some(), expected.is_some());
                    }
                    cx.notify();
                }).unwrap();
                draw(cx);
                mouse(cx, press, false);
                assert_route(cx, expected);
            }
            cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
        });
    }

    #[test]
    fn nested_close_retains_extent_and_reversal_keeps_the_displayed_clip() {
        let mut tree = super::super::tree::Tree::demo();
        let project = NodeKey::Project("/demo/pion");
        let branch = NodeKey::Branch("/demo/pion");
        let folder = NodeKey::Folder {
            cwd: "/demo/pion",
            id: "design",
        };
        tree.toggle(folder.clone());
        let before = occupied_heights(&tree.display_rows());
        tree.toggle_disclosure(branch, false);
        assert_eq!(occupied_heights(&tree.display_rows()), before);
        tree.advance_disclosures(0.055, false);
        let clipped = occupied_heights(&tree.display_rows());
        assert!(clipped.iter().sum::<f32>() < before.iter().sum());
        assert_eq!(clipped[2], 46.); // The folder header is still fully drawn.
        assert!(!tree.target_contains(&tree.display_rows()[2].row, ""));

        tree.toggle_disclosure(project.clone(), false);
        tree.advance_disclosures(0.02, false);
        let nested = occupied_heights(&tree.display_rows());
        assert!(nested.iter().sum::<f32>() < clipped.iter().sum());
        tree.toggle_disclosure(project, false);
        assert_eq!(occupied_heights(&tree.display_rows()), nested);
        tree.advance_disclosures(1., false);
        assert!(!tree.disclosures_moving());
        assert!(tree.target_contains(&tree.display_rows()[1].row, ""));
        assert_eq!(occupied_heights(&tree.display_rows()), [58., 52., 52.]);
    }
}
