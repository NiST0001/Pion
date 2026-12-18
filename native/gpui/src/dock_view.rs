//! Foreground projection of the window's retained workspace. Gesture ownership
//! and persistence stay with RootView and DockHandle.
use crate::{
    composer_view::MainView,
    dock_host::DockHandle,
    glass_window::RootView,
    p4_git::GitPanel,
    terminal_pane::TerminalPane,
    topbar::TabId,
    workspace_dock::{Axis, CLOSE_ALONG, CLOSE_CROSS, CloseTarget, Divider, Edge, MAX_DIVIDERS, Rect},
};
use pion_raytrace_lab::{glass_surface::ChatGlassSurface, scene::GLASS_FRONT_Z, ui_material::{UiLight, UiLightShape, corner_light_plane}};
use pion_ui::animation::ScalarTransition;
use std::{cell::{Cell, RefCell}, collections::BTreeMap, rc::Rc};
use gpui::{
    AnyElement, Bounds, Context, CursorStyle, Div, ElementId, Entity, FillOptions, FocusHandle, HitboxBehavior,
    KeyDownEvent, MouseDownEvent, Path, PathBuilder, PathStyle, Pixels, Point, Rgba, Role, Size, bounds,
    canvas, div, point, prelude::*, px, relative, rgb, rgba,
};
use gpui_base::Button;

pub(crate) const DOCK_CONTROL_KEYS: &str = "PionDockControl";
pub(crate) const TERMINAL_PANE_KEYS: &str = "PionDockTerminal";
const FULL: Rect = Rect { x: 0., y: 0., w: 1., h: 1. };
const DIVIDER_RADIUS: f32 = 1.5;
const CLOSE_ARROW_STROKE: f32 = 1.4;
// A small allowance for tessellation keeps the whole optical core in the opening.
const CLOSE_ARROW_OPENING: f32 = CLOSE_ARROW_STROKE * 0.5 + 0.1;
const CLOSE_ARROW_OUTLINE: f32 = 1.;
pub(crate) type DividerGlass = Rc<Cell<[Option<ChatGlassSurface>; MAX_DIVIDERS]>>;
type ArrowArms = [Option<UiLight>; 2];
const CLOSE_SLOTS: usize = 2 * MAX_DIVIDERS;
type CloseLightFrame = [Option<UiLight>; 2 * CLOSE_SLOTS];

/// A pane can have a button on both sides. Each divider side owns its own fade and arms.
#[derive(Clone, Default)]
pub(crate) struct DockCloseLights(Rc<RefCell<CloseLightsState>>);

#[derive(Default)]
struct CloseLightsState {
    frame: CloseLightFrame,
    animating: bool,
    previous: [Option<CloseFade>; CLOSE_SLOTS],
    painted: [Option<CloseFade>; CLOSE_SLOTS],
}

#[derive(Clone, Copy, PartialEq)]
struct CloseArrowBounds {
    epoch: u64,
    slot: Bounds<Pixels>,
    clip: Bounds<Pixels>,
    viewport: Size<Pixels>,
    scale: f32,
}

struct CloseFade {
    bounds: CloseArrowBounds,
    curve: ScalarTransition,
    hovered: bool,
    displayed: f32,
}

impl DockCloseLights {
    pub(crate) fn get(&self) -> CloseLightFrame {
        self.0.borrow().frame
    }

    pub(crate) fn animating(&self) -> bool {
        self.0.borrow().animating
    }

    #[cfg(all(test, target_os = "linux"))]
    fn set(&self, frame: CloseLightFrame) {
        self.0.borrow_mut().frame = frame;
    }

    fn begin_frame(&self) {
        let mut state = self.0.borrow_mut();
        state.frame = CloseLightFrame::default();
        state.animating = false;
        // Only slots painted last frame can carry a fade forward. A slot
        // omitted by the layout (e.g. settings or a narrow window) retires.
        state.previous = std::mem::take(&mut state.painted);
    }

    fn paint_arrow(&self, index: usize, source: Option<(CloseArrowBounds, ArrowArms)>, hovered: bool, reduced: bool, now: f64) -> f32 {
        let mut state = self.0.borrow_mut();
        let previous = state.previous[index].take();
        let Some((bounds, arms)) = source.filter(|(_, arms)| arms.iter().any(Option::is_some)) else { return 0.; };
        let mut fade = previous.filter(|f| f.bounds == bounds).unwrap_or_else(|| CloseFade {
            bounds, curve: ScalarTransition::default(), hovered: false, displayed: 0.,
        });
        let target = if hovered { 1. } else { 0. };
        if reduced {
            fade.curve = ScalarTransition::new(target);
        } else if hovered != fade.hovered {
            // Rebase on the last painted mix, even after a gap between frames.
            fade.curve = ScalarTransition::new(fade.displayed);
            fade.curve.retarget(now, target, if hovered { 0.160 } else { 0.220 });
        }
        fade.hovered = hovered;
        let mix = fade.curve.sample(now);
        fade.displayed = mix;
        let moving = fade.curve.active(now);
        state.animating |= moving;
        if mix > 0. {
            state.frame[2 * index..2 * index + 2].copy_from_slice(
                &arms.map(|arm| arm.map(|light| UiLight { power: light.power * mix, ..light })),
            );
        }
        if mix > 0. || moving {
            state.painted[index] = Some(fade);
        }
        mix
    }
}

#[derive(Clone, Copy)]
pub(crate) struct WorkspaceStyle {
    pub settings: bool,
    pub oneiron: bool,
    pub ui_lights: bool,
    pub forced: bool,
    pub visible: bool,
    pub enabled: bool,
    pub reduced: bool,
    /// Extra viewport above the dock for top-row Chat or Settings. Dock targets,
    /// initial headers and split-fit calculations keep the area below the bar.
    pub topbar_inset: Pixels,
    /// Seconds since `GraphicsState.started`.
    pub now: f64,
}

#[derive(Default)]
pub(crate) struct PaneSurfaces {
    pub bots: Option<Entity<crate::bots::BotPanel>>,
    pub memory: Option<Entity<crate::bots::BotPanel>>,
    pub bot_status: Option<Entity<crate::bots::BotPanel>>,
    pub creation: Vec<(crate::creation::CreationPage, Entity<crate::creation::CreationPanel>)>,
    pub tasks: Option<Entity<pion_native_dev::p4_tasks::RustTasksPanel>>,
    pub metrics: Option<AnyElement>,
    pub git: Option<Entity<GitPanel>>,
    pub terminal: Option<Entity<TerminalPane>>,
}

impl PaneSurfaces {
    fn render(&self, tab: TabId, style: WorkspaceStyle, cx: &mut Context<RootView>) -> Option<AnyElement> {
        // Both Git pages use the workbench's retained GitPanel, regardless
        // of which leaf is currently showing them.
        match tab {
            TabId::Review => Some(self.git.as_ref()?.clone().into_any_element()),
            TabId::GitTree => Some(self.git.as_ref()?.update(cx, |view, cx| view.dock_history_with_frame(style.now, style.visible && style.enabled, style.reduced || style.forced, cx)).into_any_element()),
            TabId::Terminal => Some(self.terminal.as_ref()?.clone().into_any_element()),
            _ => None,
        }
    }
}

pub(crate) fn workspace(
    dock: &DockHandle,
    content: Entity<MainView>,
    mut surfaces: PaneSurfaces,
    style: WorkspaceStyle,
    glass: &DividerGlass,
    close_lights: &DockCloseLights,
    divider_focus: &mut BTreeMap<u8, FocusHandle>,
    cx: &mut Context<RootView>,
) -> Div {
    let WorkspaceStyle { settings, forced, visible, enabled, topbar_inset, .. } = style;
    let mut area = div()
        .relative().flex_1().w_full().min_w(px(0.)).min_h(px(0.)).overflow_hidden()
        .child(measure_workspace(dock, glass, close_lights, cx.entity_id(), topbar_inset));

    if settings {
        return area.child(place(FULL).child(pane(FULL, TabId::Chat).child(body().child(content))));
    }

    let projection = dock.projection();
    let panels = projection.panels();
    let dividers = projection.dividers();
    divider_focus.retain(|path, _| dividers.iter().any(|d| d.path == *path));
    let split = !dividers.is_empty();
    // Normalized pane and divider positions stay in the original dock area.
    // Only the top Chat viewport grows upward through the chrome reservation.
    let mut targets = div().absolute().inset_0().top(topbar_inset);
    let fg = rgb(if forced { 0xffffff } else { 0xe8f4f5 });
    let epoch = dock.close_epoch();
    // Keep siblings in tab-identity order, even when a drop changes model order.
    for tab in crate::workspace_dock::dock_tabs() {
        let Some(&(_, rect)) = panels.iter().find(|&&(id, _)| id == tab) else { continue; };
        let mut panel = pane(rect, tab).when(dock.profile(), |pane| {
            pane.role(Role::TabPanel).aria_label(tab.title())
        }).when(tab == TabId::Terminal, |pane| pane.key_context(TERMINAL_PANE_KEYS));
        // The Bot directory uses the same reserved top edge as the Memory pane.
        let extension = if surfaces.bots.is_some() { px(0.) } else { chat_extension(tab, rect, topbar_inset) };
        panel = panel.top(px(rect.seam_insets()[1][0]) - extension);
        let element = match tab {
            TabId::Chat => Some(surfaces.bots.take().map(|panel| panel.into_any_element()).unwrap_or_else(|| content.clone().into_any_element())),
            // Do not present parked parent tools or metrics as subagent state.
            TabId::Tasks | TabId::Status if content.read(cx).viewing_child() => Some(div().into_any_element()),
            TabId::Tasks => surfaces.tasks.clone().map(|tasks| tasks.into_any_element()),
            TabId::Status => surfaces.metrics.take(),
            TabId::Memory | TabId::BotStatus => Some((if tab == TabId::Memory { surfaces.memory.take() }
                else { surfaces.bot_status.take() }).map(|panel| panel.into_any_element())
                .unwrap_or_else(|| empty_page(tab, split, fg, forced, style.oneiron).into_any_element())),
            TabId::Creation(page) => surfaces.creation.iter().find(|(id, _)| *id == page)
                .map(|(_, pane)| pane.clone().into_any_element()),
            TabId::Projects => unreachable!("projects are shell chrome"),
            TabId::Review | TabId::Terminal | TabId::GitTree => surfaces.render(tab, style, cx),
        };
        panel = panel.child(body().child(element.unwrap_or_else(|| {
            div().p_4().text_color(fg).child("当前窗格不可用。").into_any_element()
        })));
        targets = targets.child(place(rect).child(panel));
    }
    // Leaf strips stop at the ancestor strip. Paint the ancestor last for
    // deterministic subpixel ownership where their outer edges meet.
    for (i, divider) in dividers.into_iter().rev().enumerate() {
        let focus = enabled.then(|| divider_focus.entry(divider.path)
            .or_insert_with(|| cx.focus_handle().tab_stop(true)).clone());
        let mut strip = divider_view(divider, dock, forced, (visible && !forced).then_some((glass, i)), focus, cx);
        for target in projection.close_targets(divider.path).into_iter().flatten() {
            let index = 2 * i + usize::from(target.second);
            strip = strip.child(close_button(divider, target, index, epoch, style, dock, close_lights, cx));
        }
        targets = targets.child(place(divider.rect).overflow_hidden().child(strip));
    }
    area = area.child(targets);
    if let Some((rect, edge)) = dock.hint() {
        // The hint is normalized to the reserved dock area, not the
        // extended conversation viewport.
        area = area.child(div().absolute().inset_0().top(topbar_inset)
            .child(preview(rect, edge, forced)));
    }
    area
}

fn chat_extension(tab: TabId, rect: Rect, topbar_inset: Pixels) -> Pixels {
    if tab == TabId::Chat && rect.y == 0. { topbar_inset } else { px(0.) }
}

pub(crate) fn chat_topbar_inset(panels: &[(TabId, Rect)], topbar_inset: Pixels) -> Pixels {
    panels.iter().find(|(tab, _)| *tab == TabId::Chat)
        .map_or(px(0.), |&(tab, rect)| chat_extension(tab, rect, topbar_inset))
}

fn measure_workspace(dock: &DockHandle, glass: &DividerGlass, close_lights: &DockCloseLights,
    owner: gpui::EntityId, topbar_inset: Pixels,
) -> impl IntoElement + use<> {
    let dock = dock.clone();
    let glass = glass.clone();
    let close_lights = close_lights.clone();
    canvas(move |mut bounds: Bounds<Pixels>, _, cx| {
        // First child prepaints before either the panes or the strip canvases.
        glass.set([None; MAX_DIVIDERS]);
        close_lights.begin_frame();
        // Keeping the same measured target when the viewport expands also
        // avoids a relayout loop near the compact/split fit threshold.
        let inset = topbar_inset.min(bounds.size.height);
        bounds.origin.y += inset;
        bounds.size.height -= inset;
        if dock.measure(bounds) {
            cx.defer(move |cx| cx.notify(owner));
        }
    }, |_, _, _, _| {}).absolute().inset_0().size_full()
}

pub(crate) fn place(rect: Rect) -> Div {
    div().absolute()
        .left(relative(rect.x)).top(relative(rect.y))
        .w(relative(rect.w)).h(relative(rect.h))
}

fn pane(rect: Rect, tab: TabId) -> gpui::Stateful<Div> {
    // GPUI applies this mask in prepaint as well as paint. Chat's geometry
    // canvases read that same window content mask when publishing surfaces.
    let [[left, right], [top, bottom]] = rect.seam_insets();
    div().absolute().left(px(left)).right(px(right)).top(px(top)).bottom(px(bottom))
        .id((ElementId::from("dock-pane"), tab.key()))
        .min_w(px(0.)).min_h(px(0.)).overflow_hidden().flex().flex_col()
}

fn body() -> Div {
    div().relative().w_full().flex_1().min_w(px(0.)).min_h(px(0.))
        .flex().flex_col().overflow_hidden()
}

fn empty_page(tab: TabId, split: bool, fg: Rgba, forced: bool, oneiron: bool) -> Div {
    let message = match tab {
        TabId::Memory => "暂无本地记忆。",
        TabId::BotStatus => "暂无智能体状态。",
        _ => unreachable!(),
    };
    div().w_full().px(px(24.)).pt(px(if split { 14. } else { 24. })).flex().flex_col()
        .gap(px(8.)).text_color(fg)
        .when(forced, |d| d.bg(rgb(0x000000)))
        .when(oneiron, |d| d.items_center().text_center())
        .when(!split, |d| d.child(div().text_size(px(if oneiron { 30. } else { 24. })).child(tab.title())))
        .child(div().text_size(px(if oneiron { 19. } else { 15. })).child(message))
}

fn close_slot(axis: Axis, center_offset: f32) -> Div {
    let cross = px(axis.close_cross_offset());
    let along = px(CLOSE_ALONG);
    let start = px(center_offset) - along * 0.5;
    let slot = div().absolute();
    match axis {
        Axis::X => slot.left(cross).top(relative(0.5)).mt(start).w(px(CLOSE_CROSS)).h(along),
        Axis::Y => slot.left(relative(0.5)).ml(start).top(cross).w(along).h(px(CLOSE_CROSS)),
    }
}

fn close_arrow_points(center: Point<Pixels>, axis: Axis, second: bool) -> [Point<Pixels>; 3] {
    let outward = if second { 2.5 } else { -2.5 };
    let at = |along, across| match axis {
        Axis::X => point(center.x + px(along), center.y + px(across)),
        Axis::Y => point(center.x + px(across), center.y + px(along)),
    };
    [at(-outward, -3.75), at(outward, 0.), at(-outward, 3.75)]
}

/// Follow the union of the two rounded arms. The even-odd inner contour cuts
/// a real opening in the foreground so the underlay's red core remains visible.
fn close_arrow_path([a, tip, b]: [Point<Pixels>; 3], outer: f32, inner: Option<f32>) -> Option<Path<Pixels>> {
    let unit = |p: Point<Pixels>, q: Point<Pixels>| {
        let (x, y) = (f32::from(q.x - p.x), f32::from(q.y - p.y));
        let length = x.hypot(y);
        (x / length, y / length)
    };
    let ((ax, ay), (bx, by)) = (unit(a, tip), unit(tip, b));
    let clockwise = ax * by > ay * bx;
    let turn = if clockwise { 1. } else { -1. };
    let (u, v) = ([ay * turn, -ax * turn], [by * turn, -bx * turn]);
    let join = 1. + ax * bx + ay * by;
    let bisector = [(u[0] + v[0]) / join, (u[1] + v[1]) / join];
    let shifted = |p: Point<Pixels>, [x, y]: [f32; 2], r| point(p.x + px(x * r), p.y + px(y * r));
    let mut path = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions::even_odd().with_tolerance(0.03)));
    for r in [Some(outer), inner].into_iter().flatten() {
        let arc = point(px(r), px(r));
        let start = shifted(a, u, r);
        path.move_to(start);
        path.line_to(shifted(tip, u, r));
        path.arc_to(arc, px(0.), false, clockwise, shifted(tip, v, r));
        path.line_to(shifted(b, v, r));
        path.arc_to(arc, px(0.), false, clockwise, shifted(b, v, -r));
        path.line_to(shifted(tip, bisector, -r));
        path.line_to(shifted(a, u, -r));
        path.arc_to(arc, px(0.), false, clockwise, start);
        path.close();
    }
    path.build().ok()
}

fn close_arrow_outline(points: [Point<Pixels>; 3]) -> Option<Path<Pixels>> {
    close_arrow_path(points, CLOSE_ARROW_OPENING + CLOSE_ARROW_OUTLINE, Some(CLOSE_ARROW_OPENING))
}

fn close_arrow_lights(index: usize, axis: Axis, [a, tip, b]: [Point<Pixels>; 3],
    viewport: Size<Pixels>, clip: Bounds<Pixels>,
) -> ArrowArms {
    let mut clips = [[clip.left(), clip.top(), clip.right(), clip.bottom()].map(f32::from); 2];
    let (across, cut) = match axis { Axis::X => (1, tip.y.into()), Axis::Y => (0, tip.x.into()) };
    // Mirrored capsules: a point on either side of the centerline is nearer
    // that side's arm. Complementary clips carry the full tip just once.
    clips[0][across + 2] = clips[0][across + 2].min(cut);
    clips[1][across] = clips[1][across].max(cut);
    std::array::from_fn(|side| {
        let end = [a, b][side];
        UiLight {
            id: 12500 + (index + side * CLOSE_SLOTS) as u64,
            center: [tip.x.into(), tip.y.into()],
            viewport: [viewport.width.into(), viewport.height.into()],
            color: [1., 0.035, 0.025],
            power: 0.275,
            shape: UiLightShape::MountedSegment { end: [end.x.into(), end.y.into()], stroke: CLOSE_ARROW_STROKE,
                plane_z: corner_light_plane(GLASS_FRONT_Z, viewport.height.into()), clip: None },
        }.clipped_to(clips[side])
    })
}

// Keep the whole stroke visible on the foreground, even with lamps disabled.
// The optical core adds radiance under it; it never replaces the glyph.
fn arrow_ink(mix: f32, ui_lights: bool) -> Rgba {
    let idle = rgba(0xd4d4d484);
    let mut ink = rgb(0xd4d4d4).blend(rgb(0xe02820).opacity(mix));
    let peak = if ui_lights { 0.86 } else { 1. };
    ink.a = idle.a + (peak - idle.a) * mix;
    ink
}

fn close_button(
    Divider { axis, path, .. }: Divider, CloseTarget { tab, second, along }: CloseTarget,
    index: usize, epoch: u64, style: WorkspaceStyle, dock: &DockHandle, lights: &DockCloseLights,
    cx: &mut Context<RootView>,
) -> Div {
    let slot = close_slot(axis, along);
    let WorkspaceStyle { forced, visible, enabled, reduced, now, ui_lights, .. } = style;
    let admitted = visible && enabled && dock.admits_close(path, tab, epoch);
    let side = match (axis, second) {
        (Axis::X, false) => "左侧", (Axis::X, true) => "右侧",
        (Axis::Y, false) => "上方", (Axis::Y, true) => "下方",
    };
    let id = ElementId::from(("dock-close-pane", usize::from(path)));
    let button = Button::new((id, tab.key()))
        .absolute().inset_0().size_full().rounded(px(3.)).occlude()
        .key_context(DOCK_CONTROL_KEYS).disabled(!admitted).tab_stop(admitted)
        .accessibility_label(format!("关闭{side}「{}」分区", tab.title()))
        .when(admitted, |b| b.cursor_pointer()
            .on_hover(|_, window, _| window.refresh())
            .capture_any_mouse_down(cx.listener(move |root, event, window, cx| {
                root.press_close_pane(path, tab, epoch, event, window, cx);
            })))
        .focus_visible(|s| s.border_1().border_color(rgb(0xffffff)))
        .on_click(cx.listener(move |root, event, window, cx| {
            root.close_pane(path, tab, epoch, event, window, cx);
        }));
    let dock = dock.clone();
    let lights = lights.clone();
    // Fill the same slot as Button. The canvas samples hover without owning input;
    // Button occludes the underlying resize grab, including while disabled.
    slot.child(button).child(canvas(
        move |slot: Bounds<Pixels>, window, _| {
            let viewport = window.viewport_size();
            let clip = window.content_mask().bounds.intersect(&bounds(point(px(0.), px(0.)), viewport));
            let hit = admitted.then(|| window.insert_hitbox(slot, HitboxBehavior::Normal));
            (hit, clip, viewport)
        },
        move |slot, (hit, clip, viewport), window, cx| {
            let eligible = admitted && window.is_visible() && window.is_window_active()
                && !window.last_input_was_keyboard() && !window.last_input_was_touch()
                && !cx.has_active_drag() && dock.admits_close(path, tab, epoch)
                && gpui_base::active_focus_trap(window, cx).is_none();
            // MouseExit is a hover change, not a loss of window eligibility.
            let hovered = eligible && window.is_window_hovered() && hit.is_some_and(|h| h.is_hovered(window));
            let points = close_arrow_points(slot.center(), axis, second);
            let source = (eligible && !forced).then(|| {
                let measured = CloseArrowBounds { epoch, slot, clip, viewport, scale: window.scale_factor() };
                (measured, close_arrow_lights(index, axis, points, viewport, clip))
            });
            let mix = lights.paint_arrow(index, source, hovered, reduced, now);
            if !forced && let Some(outline) = close_arrow_outline(points) {
                window.paint_path(outline, rgba(0x000000ee).opacity(1. - 0.65 * mix));
            }
            if mix > 0. {
                for (radius, gain) in [(3.25, 0.03), (2., 0.08)] {
                    if let Some(path) = close_arrow_path(points, radius, None) {
                        window.paint_path(path, rgb(0xff1008).opacity(gain * mix));
                    }
                }
            }
            let radius = if forced && hovered { 1. } else { 0.625 + 0.4 * mix };
            let ink = if forced { rgb(0xffffff) } else { arrow_ink(mix, ui_lights) };
            if let Some(path) = close_arrow_path(points, radius, None) { window.paint_path(path, ink); }
        },
    ).absolute().inset_0().size_full())
}

pub(crate) fn divider_strip(Divider { axis, rect, ratio, .. }: Divider) -> Div {
    let [[left, right], [top, bottom]] = rect.seam_insets();
    let strip = div().absolute().overflow_hidden();
    let width = px(axis.strip_width());
    match axis {
        Axis::X => strip.left(relative(ratio)).ml(-width * 0.5).w(width).top(px(top)).bottom(px(bottom)),
        Axis::Y => strip.top(relative(ratio)).mt(-width * 0.5).h(width).left(px(left)).right(px(right)),
    }
}

fn measure_divider(glass: &DividerGlass, index: usize, dock: &DockHandle, divider: Divider) -> impl IntoElement + use<> {
    let glass = glass.clone();
    let dock = dock.clone();
    let epoch = dock.close_epoch();
    canvas(move |bounds, window, _| {
        // Workspace prepaint may have just retired this split or canceled its
        // resize. The leading canvas has already cleared the optical slots.
        if dock.close_epoch() != epoch && !dock.projection().dividers().contains(&divider) { return; }
        let mut slabs = glass.get();
        slabs[index] = crate::chat_view::measure_local_glass(bounds, window,
            |w, h| DIVIDER_RADIUS.min(w.min(h) * 0.5));
        glass.set(slabs);
    }, |_, _, _, _| {}).absolute().inset_0().size_full()
}

fn divider_view(divider: Divider, dock: &DockHandle, forced: bool, optical: Option<(&DividerGlass, usize)>, focus: Option<FocusHandle>, cx: &mut Context<RootView>) -> Div {
    let Divider { path, axis, .. } = divider;
    let x = axis == Axis::X;
    let cursor = if x { CursorStyle::ResizeLeftRight } else { CursorStyle::ResizeUpDown };
    let strip = divider_strip(divider)
        .when(forced, |s| s.child(div().absolute().inset_0().size_full()
            .rounded(px(DIVIDER_RADIUS)).bg(rgb(0x000000)).border_1().border_color(rgb(0xffffff))))
        .when_some(optical, |s, (glass, i)| s.child(measure_divider(glass, i, dock, divider)));
    let grab = div().absolute().inset_0().size_full()
        .id(("dock-divider", usize::from(path))).when_some(focus, |d, focus| {
        d.track_focus(&focus).key_context(DOCK_CONTROL_KEYS)
            .role(Role::Splitter)
            .aria_label(if x { "左右分区，按左右方向键调整" } else { "上下分区，按上下方向键调整" })
            .occlude().cursor(cursor)
            .focus_visible(|s| s.rounded(px(DIVIDER_RADIUS)).border_1().border_color(rgb(if forced { 0xffffff } else { 0xa8a8a8 })))
            .on_any_mouse_down(cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                // GPUI's automatic click focus runs later in the bubble phase.
                window.prevent_default();
                root.start_divider(path, &focus, event, window, cx);
            }))
            .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                if (x && matches!(key, "left" | "right")) || (!x && matches!(key, "up" | "down")) {
                    root.step_divider(path, event, window, cx);
                }
            }))
    });
    strip.child(grab)
}

pub(crate) fn preview(rect: Rect, edge: Edge, forced: bool) -> Div {
    let title = match edge {
        Edge::Left => "← 左侧分区",
        Edge::Right => "右侧分区 →",
        Edge::Top => "↑ 上方分区",
        Edge::Bottom => "↓ 下方分区",
        Edge::Center => "↔ 交换分区",
    };
    let ink = rgb(if forced { 0xffffff } else { 0xd4d4d4 });
    // A light wash identifies the full drop region without a decorative rim.
    place(rect).overflow_hidden().flex().items_center().justify_center()
        .when(forced, |region| region.border_1().border_color(ink))
        .when(!forced, |region| region.bg(rgba(0xb0b0b018)))
        .child(div().max_w(relative(1.)).truncate().when(forced, |label| label.border_1().border_color(ink))
            .bg(rgb(0x000000)).text_color(ink).text_size(px(15.))
            .px(px(6.)).py(px(3.)).child(title))
}

#[cfg(test)]
mod fade_tests {
    use super::*;
    use gpui::size;

    fn source() -> (CloseArrowBounds, ArrowArms) {
        let viewport = size(px(600.), px(400.));
        let slot = bounds(point(px(24.), px(32.)), size(px(12.), px(24.)));
        let clip = bounds(point(px(0.), px(0.)), viewport);
        let arms = close_arrow_lights(0, Axis::X, close_arrow_points(slot.center(), Axis::X, false), viewport, clip);
        (CloseArrowBounds { epoch: 1, slot, clip, viewport, scale: 1. }, arms)
    }

    #[test]
    fn each_side_of_every_divider_has_two_distinct_close_lights() {
        let lights = DockCloseLights::default();
        let (bounds, _) = source();
        for index in 0..CLOSE_SLOTS {
            let arms = close_arrow_lights(index, Axis::X, close_arrow_points(bounds.slot.center(), Axis::X, false),
                bounds.viewport, bounds.clip);
            lights.paint_arrow(index, Some((bounds, arms)), true, true, 0.);
        }
        let ids: std::collections::HashSet<_> = lights.get().into_iter().flatten().map(|l| l.id).collect();
        assert_eq!(ids.len(), CLOSE_SLOTS * 2);
    }

    #[test]
    fn chevrons_face_their_pane_and_share_one_clipped_tip() {
        let (measure, _) = source();
        let center = measure.slot.center();
        for axis in [Axis::X, Axis::Y] {
            for second in [false, true] {
                let points = close_arrow_points(center, axis, second);
                let along = |p: Point<Pixels>| if axis == Axis::X { p.x } else { p.y };
                assert_eq!(along(points[1]) > along(center), second);
                assert_eq!(along(points[0]) < along(center), second);
                assert_eq!(along(points[0]), along(points[2]));
                let [a, b] = close_arrow_lights(1, axis, points, measure.viewport, measure.clip).map(Option::unwrap);
                let clip = |light: UiLight| match light.shape {
                    UiLightShape::MountedSegment { clip: Some(clip), .. } => clip,
                    _ => panic!("expected clipped capsule arm"),
                };
                let (across, cut) = if axis == Axis::X { (1, f32::from(center.y)) } else { (0, f32::from(center.x)) };
                assert_eq!([clip(a)[across + 2], clip(b)[across]], [cut; 2]);
                assert_eq!(a.center, b.center);
                assert_ne!(a.id, b.id);
            }
        }
    }

    #[test]
    fn arrow_stroke_turns_red_instead_of_fading_into_the_emitter() {
        for lamps in [false, true] {
            let [idle, mid, lit] = [0., 0.5, 1.].map(|mix| arrow_ink(mix, lamps));
            assert!(idle.a < mid.a && mid.a < lit.a && lit.a > 0.8);
            assert!(idle.g > mid.g && mid.g > lit.g);
            assert!((0.85..0.90).contains(&lit.r) && lit.g < 0.2 && lit.b < 0.2);
        }
    }

    #[test]
    fn arrow_uses_the_corner_light_plane_at_each_scale() {
        for height in [400., 800., 1600.] {
            let viewport = size(px(height * 1.5), px(height));
            let clip = bounds(point(px(0.), px(0.)), viewport);
            for axis in [Axis::X, Axis::Y] {
                let points = close_arrow_points(point(px(100.), px(100.)), axis, false);
                for light in close_arrow_lights(0, axis, points, viewport, clip).into_iter().flatten() {
                    let UiLightShape::MountedSegment { plane_z, .. } = light.shape else { panic!("mounted arrow"); };
                    assert_eq!(plane_z, corner_light_plane(GLASS_FRONT_Z, height));
                }
            }
        }
    }

    #[test]
    fn outline_surrounds_all_four_chevrons_without_covering_the_light() {
        let center = point(px(30.25), px(44.5));
        for axis in [Axis::X, Axis::Y] {
            for second in [false, true] {
                let points = close_arrow_points(center, axis, second);
                let outline = close_arrow_outline(points).expect("chevron band tessellates");
                let covers = |p: Point<Pixels>| outline.vertices.chunks_exact(3).any(|vertices| {
                    let a = vertices[0].xy_position;
                    let b = vertices[1].xy_position;
                    let c = vertices[2].xy_position;
                    let side = |a: Point<Pixels>, b: Point<Pixels>, p: Point<Pixels>| {
                        f32::from(b.x - a.x) * f32::from(p.y - a.y) - f32::from(b.y - a.y) * f32::from(p.x - a.x)
                    };
                    let area = side(a, b, c);
                    area != 0. && [side(a, b, p), side(b, c, p), side(c, a, p)].iter().all(|d| d * area >= 0.)
                });
                let r = px(CLOSE_ARROW_STROKE * 0.5);
                for p in points {
                    for (dx, dy) in [(px(0.), px(0.)), (r, px(0.)), (-r, px(0.)), (px(0.), r), (px(0.), -r)] {
                        assert!(!covers(point(p.x + dx, p.y + dy)), "emitter covered: {axis:?} {second}");
                    }
                }
                let tip = points[1];
                let out = px(if second { 1.3 } else { -1.3 });
                assert!(covers(match axis { Axis::X => point(tip.x + out, tip.y), Axis::Y => point(tip.x, tip.y + out) }));
            }
        }
    }

    #[test]
    fn hover_fades_and_retargets_from_the_last_painted_mix() {
        let lights = DockCloseLights::default();
        let source = source();
        let paint = |now, hovered| {
            lights.begin_frame();
            assert!(!lights.animating());
            lights.paint_arrow(0, Some(source), hovered, false, now)
        };
        assert_eq!(paint(0., true), 0.);
        assert!(lights.animating());
        assert_eq!(lights.get(), CloseLightFrame::default());
        let rising = paint(0.08, true);
        assert_eq!(rising, 0.5);
        let [a, b, ..] = lights.get();
        assert_eq!([a, b].map(|arm| arm.unwrap().power), [0.1375; 2]);
        // A late exit/re-entry uses the last painted mix, even if the old
        // curve would have finished by the time of this frame.
        assert_eq!(paint(1., false), rising);
        let falling = paint(1.11, false);
        assert!(falling > 0. && falling < rising);
        assert_eq!(paint(2., true), falling);
        assert_eq!(paint(2.17, true), 1.);
        assert_eq!(lights.get()[..2], source.1);
        assert!(lights.get()[2..].iter().all(Option::is_none));
        assert!(!lights.animating());
        assert_eq!(paint(3., false), 1.);
        // Painting another idle slot preserves the current frame's tick.
        lights.paint_arrow(1, Some(source), false, false, 3.);
        assert!(lights.animating());
        assert_eq!(paint(3.23, false), 0.);
        assert_eq!(lights.get(), CloseLightFrame::default());
        assert!(!lights.animating());
    }

    #[test]
    fn reduced_is_instant_and_invalid_or_unpainted_slots_retire() {
        let lights = DockCloseLights::default();
        let original = source();
        let paint = |source, hovered, reduced| {
            lights.begin_frame();
            lights.paint_arrow(0, source, hovered, reduced, 0.)
        };
        assert_eq!(paint(Some(original), true, true), 1.);
        assert!(!lights.animating());
        assert_eq!(paint(Some(original), false, true), 0.);
        assert_eq!(lights.get(), CloseLightFrame::default());
        for changed in [
            (CloseArrowBounds { epoch: 2, ..original.0 }, original.1),
            (CloseArrowBounds { scale: 2., ..original.0 }, original.1),
        ] {
            assert_eq!(paint(Some(original), true, true), 1.);
            assert_eq!(paint(Some(changed), false, false), 0.);
            assert!(!lights.animating());
        }
        assert_eq!(paint(Some(original), true, true), 1.);
        assert_eq!(paint(Some((original.0, [None; 2])), true, false), 0.);
        assert_eq!(paint(Some(original), false, false), 0.);
        assert_eq!(paint(Some(original), true, true), 1.);
        lights.begin_frame(); // Settings or a collapsed split omits this slot.
        assert_eq!(paint(Some(original), false, false), 0.);
        assert_eq!(lights.get(), CloseLightFrame::default());
        assert!(!lights.animating());
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::workspace_dock::DockLayout;
    use gpui::{AnyWindowHandle, Render, Window, WindowBounds, WindowOptions, bounds, point, size};

    const AREA: [f32; 2] = [1200., 640.];

    #[test]
    fn top_chat_keeps_only_scrollable_chrome_space_when_split() {
        let single = DockLayout::default();
        let side = single.preview(TabId::Memory, TabId::Chat, Edge::Right, AREA).unwrap();
        let bottom = single.preview(TabId::Memory, TabId::Chat, Edge::Top, AREA).unwrap();
        assert_eq!(chat_topbar_inset(&single.panels(), px(91.)), px(91.));
        assert_eq!(chat_topbar_inset(&side.panels(), px(91.)), px(91.));
        assert_eq!(chat_topbar_inset(&bottom.panels(), px(91.)), px(0.));
        assert_eq!(chat_topbar_inset(&side.panels(), px(0.)), px(0.));
        for (tab, rect) in side.panels() {
            assert_eq!(chat_extension(tab, rect, px(91.)), px(if tab == TabId::Chat { 91. } else { 0. }));
        }
    }

    struct SplitFixture {
        dock: DockHandle,
        glass: DividerGlass,
        panes: Rc<Cell<[Option<Bounds<Pixels>>; 3]>>,
        close_slots: Rc<Cell<[[Option<Bounds<Pixels>>; 2]; 2]>>,
        close_lights: DockCloseLights,
        collect: bool,
        topbar_inset: Rc<Cell<Pixels>>,
    }

    impl Render for SplitFixture {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let layout = self.dock.projection();
            self.panes.set([None; 3]);
            self.close_slots.set([[None; 2]; 2]);
            // The headless platform is Hidden. Declare visible layout only for
            // measuring these prepaint bounds, with no input or GPU owner.
            let inset = self.topbar_inset.get();
            let area = div().absolute().left(px(100.)).top(px(91.) - inset)
                .w(px(AREA[0])).h(px(AREA[1]) + inset).overflow_hidden()
                .child(measure_workspace(&self.dock, &self.glass, &self.close_lights, cx.entity_id(), inset));
            let mut targets = div().absolute().inset_0().top(inset);
            for (i, (tab, rect)) in layout.panels().into_iter().enumerate() {
                let panes = self.panes.clone();
                targets = targets.child(place(rect).child(pane(rect, tab)
                    .top(px(rect.seam_insets()[1][0]) - chat_extension(tab, rect, inset)).child(canvas(move |b, _, _| {
                    let mut slots = panes.get();
                    slots[i] = Some(b);
                    panes.set(slots);
                }, |_, _, _, _| {}).absolute().inset_0().size_full())));
            }
            for (i, divider) in layout.dividers().into_iter().rev().enumerate() {
                let mut strip = divider_strip(divider).when(self.collect, |d| d.child(measure_divider(&self.glass, i, &self.dock, divider)));
                for target in layout.close_targets(divider.path).into_iter().flatten() {
                    let slots = self.close_slots.clone();
                    let side = usize::from(target.second);
                    strip = strip.child(close_slot(divider.axis, target.along).child(canvas(move |bounds, _, _| {
                        let mut frame = slots.get();
                        frame[i][side] = Some(bounds);
                        slots.set(frame);
                    }, |_, _, _, _| {}).absolute().inset_0().size_full()));
                }
                targets = targets.child(place(divider.rect).overflow_hidden().child(strip));
            }
            div().size_full().child(area.child(targets))
        }
    }

    #[test]
    fn split_glass_matches_measured_gap_moves_and_retires() {
        gpui_platform::headless().run(|cx| {
            let dock = DockHandle::default();
            dock.measure(bounds(point(px(100.), px(91.)), size(px(AREA[0]), px(AREA[1]))));
            dock.enabled(true);
            let two = DockLayout::default().preview(TabId::Memory, TabId::Chat, Edge::Right, AREA).unwrap();
            let three = two.preview(TabId::Status, TabId::Chat, Edge::Bottom, AREA).unwrap();
            let parallel = two.preview(TabId::Status, TabId::Chat, Edge::Right, AREA).unwrap();
            dock.restore(two);
            let glass = DividerGlass::default();
            let panes = Rc::<Cell<_>>::default();
            let close_slots = Rc::<Cell<_>>::default();
            let close_lights = DockCloseLights::default();
            let topbar_inset = Rc::new(Cell::new(px(0.)));
            let win = cx.open_window(WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds(point(px(0.), px(0.)), size(px(1440.), px(800.))))),
                ..Default::default()
            }, |_, cx| cx.new(|_| SplitFixture {
                dock: dock.clone(), glass: glass.clone(), panes: panes.clone(),
                close_slots: close_slots.clone(), close_lights: close_lights.clone(), collect: true,
                topbar_inset: topbar_inset.clone(),
            })).unwrap();
            AnyWindowHandle::from(win).update(cx, |_, window, cx| {
                let draw = |window: &mut Window, cx: &mut gpui::App| { window.refresh(); window.draw(cx).clear(cx); };
                let near = |a: f32, b: f32| assert!((a - b).abs() <= 0.51, "{a} vs {b}");
                draw(window, cx);
                let upright = glass.get()[0].expect("measured vertical strip").surface;
                let [leading, trailing] = close_slots.get()[0].map(Option::unwrap);
                let x = upright.x + upright.width * 0.5;
                let y = upright.y + upright.height * 0.5;
                near(leading.center().x.into(), x);
                near(trailing.center().x.into(), x);
                near(leading.center().y.into(), y - 14.);
                near(trailing.center().y.into(), y + 14.);
                near((trailing.top() - leading.bottom()).into(), 4.);

                dock.restore(parallel);
                draw(window, cx);
                for pair in close_slots.get() {
                    let [left, right] = pair.map(Option::unwrap);
                    near(left.center().y.into(), y - 14.);
                    near(right.center().y.into(), y + 14.);
                }

                dock.restore(three.clone());
                draw(window, cx);
                let [horizontal, vertical, ..] = glass.get();
                let (horizontal, vertical) = (horizontal.unwrap().surface, vertical.unwrap().surface);
                let [first, second, right] = panes.get().map(|b| b.expect("measured pane"));
                near(vertical.width, 16.);
                near(horizontal.height, 14.);
                near(vertical.corner_radius, DIVIDER_RADIUS);
                near(vertical.x, first.right().into());
                near(vertical.x + vertical.width, right.left().into());
                near(horizontal.x + horizontal.width, vertical.x);
                near(horizontal.y, first.bottom().into());
                near(horizontal.y + horizontal.height, second.top().into());
                let [[top_slot, bottom_slot], [no_slot, right_slot]] = close_slots.get();
                assert!(no_slot.is_none());
                let [top_slot, bottom_slot, right_slot] = [top_slot, bottom_slot, right_slot].map(Option::unwrap);
                // The horizontal strip ends at the ancestor's visible edge,
                // one half of the vertical strip short of the raw split.
                let horizontal_mid = horizontal.x + horizontal.width * 0.5;
                near(top_slot.center().x.into(), horizontal_mid - 14.);
                near(bottom_slot.center().x.into(), horizontal_mid + 14.);
                near(top_slot.center().y.into(), horizontal.y + 7.);
                near(bottom_slot.center().y.into(), horizontal.y + 7.);
                near(right_slot.center().x.into(), vertical.x + 8.);
                near(right_slot.center().y.into(), vertical.y + vertical.height * 0.5);
                near(right_slot.size.width.into(), 12.);
                near(top_slot.size.width.into(), 24.);
                // Expanding the top Chat viewport leaves the retained dock,
                // divider glass, close targets and lower/sibling panes in place.
                let original_panes = panes.get();
                let original_glass = glass.get();
                let original_slots = close_slots.get();
                topbar_inset.set(px(91.));
                draw(window, cx);
                let [extended, lower, sibling] = panes.get().map(Option::unwrap);
                near(extended.top().into(), 0.);
                near(extended.bottom().into(), first.bottom().into());
                assert_eq!(Some(lower), original_panes[1]);
                assert_eq!(Some(sibling), original_panes[2]);
                assert_eq!(glass.get(), original_glass);
                assert_eq!(close_slots.get(), original_slots);
                topbar_inset.set(px(0.));
                draw(window, cx);
                // Insets and optical bounds move together when the ancestor resizes.
                dock.restore(three.resized(1, 0.55, AREA).unwrap());
                draw(window, cx);
                near(glass.get()[1].unwrap().surface.x, vertical.x + 60.);
                assert_eq!(dock.close_pane(2, TabId::Status), Some(TabId::Chat));
                draw(window, cx);
                assert!(glass.get()[0].is_some() && glass.get()[1].is_none());
                assert_eq!(dock.close_pane(1, TabId::Memory), Some(TabId::Chat));
                let viewport = window.viewport_size();
                let [a, b] = close_arrow_lights(0, Axis::X,
                    close_arrow_points(right_slot.center(), Axis::X, true), viewport,
                    bounds(point(px(0.), px(0.)), viewport));
                assert!(a.is_some() && b.is_some());
                let mut frame = CloseLightFrame::default();
                frame[..2].copy_from_slice(&[a, b]);
                close_lights.set(frame);
                draw(window, cx);
                assert_eq!(glass.get(), [None; MAX_DIVIDERS]);
                assert_eq!(close_lights.get(), CloseLightFrame::default());
            }).unwrap();
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }
}
