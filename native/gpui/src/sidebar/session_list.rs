//! The ordinary session tree and its measured row apertures.
use gpui::{Context, Div, FontWeight, Role, SharedString, Window, div, prelude::*, px, rgb, rgba};
use gpui_base::Button;
use pion_ui::sidebar::{SidebarMode, SidebarPose};

use crate::controls::primary_activation;

use super::{
    SidebarView,
    session_orbit::MARK_BOX,
    session_route,
    tree::{DisplayRow, NodeKey, Row, SessionKey},
};

mod measured_row;
mod selected_glass;
use measured_row::MeasuredRow;

const HEADER_HEIGHT: f32 = 48.;
const TAIL: f32 = 10.;
const MARK_GAP: f32 = 12.;
// The 20 px marker slot leaves 1.5 px outside the ring's outer radius.
// Two more pixels place the action/glass edge 3.5 px left of that ring.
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
            key: NodeKey::Branch(_),
            ..
        } => 52.,
        _ => 46.,
    }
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
    pub(super) fn session_row_count(&self) -> usize {
        // The heading occupies motion slot zero on both sides of the flight.
        1 + self.tree.project_rows(&self.project.query).len()
    }

    pub(super) fn session_rows_enabled(&mut self) -> bool {
        !self.panel_open
            && !self.session_marks_blocked
            && !self.motion.is_animating()
            && self.motion.mode() == SidebarMode::Sessions
            && !self.width.active(self.now)
    }

    pub(super) fn select_session_row(&mut self, key: &SessionKey) {
        self.tree.select(key.clone());
    }

    pub(super) fn render_session_list(
        &mut self,
        width: f32,
        extent: [f32; 2],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let enabled = self.session_rows_enabled() && window.is_visible() && window.is_window_active();
        let selected_glass = crate::glass_window::RootView::selected_session_glass(&cx.entity(), window, cx);
        if let Some(glass) = &selected_glass { glass.set(None); }
        let rows = self.tree.project_rows(&self.project.query);
        let searching = !self.project.query.is_empty();
        let heights = occupied_heights(&rows);
        let count = 1 + rows.len();
        let pose = |i| self.motion.pose(SidebarMode::Sessions, i, count, extent);
        let forced = self.forced_colors;
        let color = |ink| rgb(if forced { 0xffffff } else { ink });
        let insets = Insets::new(width);
        let heading_pose = pose(0);
        let heading_label = div().flex_none().whitespace_nowrap().child("项目");
        #[cfg(test)]
        let heading_label = tests::measure_label(heading_label, tests::Label::Heading);
        let header_enabled = enabled && heading_pose.interactive;
        let tools = self.render_project_tools(insets.gutter, header_enabled, window, cx);
        let header = div()
                .flex_none()
                .h(px(HEADER_HEIGHT))
                .w_full()
                .pl(px(insets.gutter))
                .pr(px(insets.gutter))
                .flex()
                .items_center()
                .gap(px(insets.heading_gap))
                .id("session-list-heading")
                .text_size(px(20.))
                .line_height(gpui::relative(1.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color(0xb6c8d4))
                .child(heading_label.id("session-project-title").when(heading_pose.interactive, |title| title.role(Role::Heading).aria_label("项目")))
                .child(div().flex_1().h(px(insets.guide)).bg(if forced {
                    rgba(0xffffff99)
                } else {
                    rgba(0xb7d4e343)
                }))
                .child(self.project_header_actions(header_enabled, cx));
        // One flight slot for the header and tools, inside the original scroll clip.
        let mut content = div().w_full().flex().flex_col().pb(px(TAIL)).child(
            div().relative().flex_none().w_full().flex().flex_col()
                .left(px(heading_pose.offset[0])).top(px(heading_pose.offset[1]))
                .opacity(heading_pose.opacity).child(header).child(tools),
        );
        if searching && rows.is_empty() {
            content = content.child(div().px(px(insets.gutter)).py(px(6.))
                .text_size(px(13.)).text_color(color(0xb6c8d4)).child("没有匹配的项目会话"));
        }
        for (
            index,
            (
                DisplayRow {
                    row,
                    disclosure,
                    in_target,
                    ..
                },
                occupied,
            ),
        ) in rows.into_iter().zip(heights).enumerate()
        {
            let height = row_height(&row);
            let SidebarPose {
                offset,
                opacity,
                interactive,
                ..
            } = self
                .motion
                .pose(SidebarMode::Sessions, index + 1, count, extent);
            if opacity <= 0.001 || occupied <= 0. {
                // Preserve occupied extent and motion indices even if no ink is drawn.
                content = content.child(div().h(px(occupied)).flex_none());
                continue;
            }
            let (id, name, depth, size, weight, ink) = match &row {
                Row::Group {
                    key, name, depth, ..
                } => {
                    let (id, size, weight, ink) = match key {
                        NodeKey::Project(path) => (format!("project:{path}"), 28., FontWeight::BOLD, 0xf4f9fc),
                        NodeKey::BackendProject(project) => (format!("backend-project:{project}"), 28., FontWeight::BOLD, 0xf4f9fc),
                        NodeKey::Branch(cwd) => (format!("branch:{cwd}"), 21., FontWeight::SEMIBOLD, 0xa7d8f9),
                        NodeKey::BackendFolder { cwd, id } => (format!("backend-folder:{}:{cwd}{id}", cwd.len()), 21., FontWeight::NORMAL, 0xc5d0da),
                        NodeKey::Folder { cwd, id } => (format!("folder:{}:{cwd}{id}", cwd.len()), 21., FontWeight::NORMAL, 0xc5d0da),
                    };
                    let name = match name {
                        std::borrow::Cow::Borrowed(text) => SharedString::from(*text),
                        std::borrow::Cow::Owned(text) => SharedString::from(text.clone()),
                    };
                    (id, name, *depth, size, weight, ink)
                },
                Row::Session {
                    key,
                    name,
                    depth,
                    selected,
                } => {
                    let weight = if *selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    };
                    (
                        match key {
                            SessionKey::Backend { project, route } => format!("backend-session:{}:{project}{route}", project.len()),
                            _ => format!("session:{}", session_route(key)),
                        },
                        SharedString::from(name.to_string()),
                        *depth,
                        21.,
                        weight,
                        0xe7eef4,
                    )
                }
            };
            let id = SharedString::from(id);
            let mark_x = insets.mark_x(depth);
            let session = matches!(&row, Row::Session { .. });
            let (session_x, session_width) = session_span(width, mark_x);
            // Indentation guides stay outside the session's shared action/glass span.
            let mut presentation = div().relative().w_full().h(px(height)).opacity(opacity)
                .font_weight(weight).text_size(px(size)).line_height(px(size + 8.))
                .text_color(color(ink));
            let mut button = Button::new(id.clone())
                .relative()
                .opacity(opacity)
                .w_full()
                .h(px(height))
                .flex_none()
                .pl(px(if session { mark_x - session_x } else { mark_x }))
                .pr(px(if session { (insets.gutter - SESSION_RIGHT_INSET).max(0.) } else { insets.gutter }))
                .gap(px(MARK_GAP))
                .justify_start()
                .items_center()
                .overflow_hidden()
                .font_weight(weight)
                .text_size(px(size)).line_height(px(size + 8.))
                .text_color(color(ink))
                .focus_visible(move |style| {
                    if session {
                        style.rounded(px(selected_glass::CORNER)).border_1().border_color(rgb(0xffffff))
                    } else {
                        style.border_0().underline()
                    }
                })
                .accessibility_label(match &row {
                    Row::Session { key, .. } => format!("{name}，{}", key.source()).into(),
                    _ => name.clone(),
                });
            // Draw only guides that clear the shared ring's marker slot.
            for level in 0..depth.min(insets.max_depth) {
                let x = insets.mark_x(level) + (MARK_BOX - insets.guide) * 0.5;
                if x + insets.guide > mark_x {
                    break;
                }
                let guide = div()
                        .absolute()
                        .left(px(x))
                        .top(px(0.))
                        .bottom(px(0.))
                        .w(px(insets.guide))
                        .bg(if forced {
                            rgba(0xffffff99)
                        } else {
                            rgba(0xa8c4d044)
                        });
                if session {
                    presentation = presentation.child(guide);
                } else {
                    button = button.child(guide);
                }
            }
            let (expanded, selected) = match &row {
                Row::Group { expanded, .. } => (Some(*expanded), false),
                Row::Session { selected, .. } => (None, *selected),
            };
            button = if let Some(expanded) = expanded {
                button.aria_expanded(expanded)
            } else {
                button.selected(selected).aria_selected(selected)
            };
            if selected && in_target && forced {
                button = button.rounded(px(selected_glass::CORNER)).border_1().border_color(color(0xffffff));
            }
            let row_glass = (selected && in_target && !forced).then(|| selected_glass.clone()).flatten();
            let revealed = in_target && occupied >= height;
            let filtered_folder = self.tree.status_filter_active()
                && matches!(&row, Row::Group { key: NodeKey::BackendFolder { .. }, .. });
            let enabled = enabled && interactive && revealed && !(searching && expanded.is_some()) && !filtered_folder;
            let menu = (enabled && self.project.task_history_available && matches!(&row, Row::Session { .. }))
                .then(|| (cx.entity(), row.clone()));
            let guard_press = menu.is_none();
            button = self.session_marker_button(button, id, disclosure, selected && in_target, enabled, cx);
            let pending = matches!(&row, Row::Session { key: SessionKey::Backend { project, route }, .. }
                if self.has_pending_marker(project, route));
            if pending {
                button = button.accessibility_label(format!("{name}，有待处理请求"));
            }
            let label = div().min_w(px(0.)).truncate().child(name);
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
                button = button.child(title);
            } else {
                button = button.child(label);
            }
            button = button.when(enabled, |button| {
                button.when(guard_press, |button| button.capture_any_mouse_down(cx.listener(Self::guard_project_press)))
                    .on_click(cx.listener(move |this, event, window, cx| {
                    // The measured button owns pointer, keyboard and accessibility
                    // activation. Recheck intent in case an ancestor closed since paint.
                    if !primary_activation(event)
                        || !this.session_rows_enabled()
                        || !window.is_visible()
                        || !window.is_window_active()
                        || !this.project_activate(event, window, cx)
                        || (!this.project.query.is_empty() && matches!(&row, Row::Group { .. }))
                        || (this.tree.status_filter_active() && matches!(&row, Row::Group { key: NodeKey::BackendFolder { .. }, .. }))
                        || !this.tree.target_contains(&row, &this.project.query)
                    {
                        return;
                    }
                    this.session_scroll.cancel();
                    match &row {
                        Row::Group { key, .. } => {
                            let moving = this.tree.disclosures_moving();
                            this.tree
                                .toggle_disclosure(key.clone(), this.reduced || this.forced_colors);
                            if !moving && this.tree.disclosures_moving() {
                                this.fold_last = None;
                            }
                        }
                        Row::Session { key, .. } => {
                            this.select_session_row(key);
                            if this.tree.is_backend() { this.shared.borrow_mut().request_chat = true; }
                        },
                    }
                    cx.notify();
                    window.refresh();
                }))
            });
            content = content.child(MeasuredRow {
                button: Some(button),
                presentation: session.then_some(presentation),
                button_x: if session { session_x } else { 0. },
                button_width: session.then_some(session_width),
                glass: row_glass,
                menu,
                occupied,
                height,
                offset,
                enabled,
            });
        }
        #[cfg(test)]
        let content = tests::measure_list(content);
        content
    }
}

#[cfg(test)]
mod tests {
    use super::super::rail::RailLayout;
    use super::*;
    use gpui::{Bounds, Global, Pixels, TextOverflow, WhiteSpace};

    #[derive(Default)]
    struct Measurements {
        rows: Vec<Bounds<Pixels>>,
        clip: Bounds<Pixels>,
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

    pub(super) fn measure_list(content: Div) -> Div {
        content.on_children_prepainted(|rows, window, cx| {
            if cx.has_global::<Measurements>() {
                let m = cx.global_mut::<Measurements>();
                m.rows = rows;
                m.clip = window.content_mask().bounds;
            }
        })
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
                let ring_left = marker + MARK_BOX * 0.5 - 8.5;
                assert!((ring_left - left - 3.5).abs() < 0.001);
                assert!((left + span - (width - 10.)).abs() < 0.001);
                assert_eq!(left + (marker - left), marker);
                let title_width = span - (marker - left) - MARK_BOX - MARK_GAP
                    - (insets.gutter - SESSION_RIGHT_INSET).max(0.);
                assert!(title_width >= 55.99);
            }
        }
    }

    #[test]
    fn deep_rows_keep_title_space_at_rail_width() {
        for width in [117., 179., 180., 280., 416.] {
            let insets = Insets::new(width);
            assert!(insets.mark_x(0) >= 6.);
            assert!(insets.mark_x(4) > insets.mark_x(3));
            let label_width =
                width - insets.mark_x(usize::MAX) - MARK_BOX - MARK_GAP - insets.gutter;
            assert!(label_width >= 59.99);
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
                (390., 463. + super::super::project::INITIAL_HEIGHT, false, true),
                (1000., 800., false, true),
            ] {
                cx.set_global(Measurements::default());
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
                            view.motion.toggle(0., view.row_count());
                            view.advance(win, true, false, false, cx);
                            if partial {
                                view.tree.toggle_disclosure(
                                    NodeKey::Branch("/demo/pion-feature"),
                                    false,
                                );
                                // Half of the 135 ms opening travel: a 23 px aperture.
                                view.tree.advance_disclosures(0.0675, false);
                            }
                            view
                        })
                    })
                    .unwrap();
                let view = handle.read(cx).unwrap();
                assert_eq!(view.chat_route(), (false, String::new())); // No implied row selection.
                let scroll = view.session_scroll.native().bounds();
                let layout = RailLayout::new(h);
                assert!((scroll.top().as_f32() - layout.content_top).abs() <= 1.);
                assert!((scroll.bottom().as_f32() - layout.content_bottom).abs() <= 1.);
                assert_eq!(
                    scroll.size.width.as_f32(),
                    (w - 250.).min(super::super::WIDE)
                );
                // Headless GPUI prepaints real bounds even though it emits no light.
                let m = cx.global::<Measurements>();
                let tools_height = super::super::project::INITIAL_HEIGHT;
                let mut expected = vec![px(48. + tools_height), px(58.), px(52.), px(46.), px(46.), px(52.)];
                if partial {
                    expected.push(px(23.));
                    assert_eq!(m.feature_font, px(21.));
                    assert!(m.feature_clip.size.height > px(0.));
                    let expected_bottom = (scroll.top() + px(325. + tools_height)).min(scroll.bottom());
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
                assert_eq!(m.project_size, px(if row_visible(1) { 28. } else { 0. }));
                assert_eq!(m.title_size, px(if row_visible(2) { 21. } else { 0. }));
                assert!((m.clip.top() - scroll.top()).as_f32().abs() <= 1.);
                assert!((m.clip.bottom() - scroll.bottom()).as_f32().abs() <= 1.);
                let max = view.session_scroll.native().max_offset().y.as_f32();
                let content_height = tools_height + if partial { 335. } else { 312. };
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
                            view.chat_route(),
                            (false, "18:/demo/pion-feature/demo/sessions/sidebar".into())
                        );
                        view.tree.toggle(project);
                        assert!(view.tree.rows().iter().any(|row| matches!(row,
                        Row::Session { key: selected, selected: true, .. } if selected == &key)));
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
