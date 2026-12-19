//! Ordered glass layout snapshots, descriptor admission, and same-frame replay bounds.
use std::rc::Rc;
use gpui::{AnyElement, App, Bounds, ElementId, GlobalElementId, InspectorElementId, LayoutId, Pixels, Window,
    canvas, prelude::*, px, size};
use pion_raytrace_lab::glass_surface::{ChatGlassSurface, GlassPose};
use crate::{chat_view::OverlayGlass, controls::content_glass::{self, SurfaceLevel}, topbar::{TopbarShared, TopbarState}};

pub(super) struct LayoutGlass {
    ordinary: Vec<ChatGlassSurface>,
    divider_count: usize,
    poses: Vec<(ChatGlassSurface, GlassPose)>,
    normal_front: Vec<(ChatGlassSurface, f32, bool)>,
    cards: Vec<ChatGlassSurface>,
    transcript: Vec<(ChatGlassSurface, f32, bool)>,
}

impl LayoutGlass {
    #[cfg(test)]
    pub(super) fn sync(previous: &mut Option<Self>, ordinary: impl Iterator<Item = ChatGlassSurface> + Clone,
        publish: impl FnOnce(&[ChatGlassSurface]) -> Result<bool, String>,
    ) -> Result<bool, String> {
        Self::sync_depth(previous, ordinary, std::iter::empty(), std::iter::empty(), |ordinary, _, _| publish(ordinary))
    }

    #[cfg(test)]
    fn sync_depth(previous: &mut Option<Self>, ordinary: impl Iterator<Item = ChatGlassSurface> + Clone,
        front: impl Iterator<Item = (ChatGlassSurface, f32)> + Clone,
        cards: impl Iterator<Item = ChatGlassSurface> + Clone,
        publish: impl FnOnce(&[ChatGlassSurface], &[(ChatGlassSurface, f32)], &[ChatGlassSurface]) -> Result<bool, String>,
    ) -> Result<bool, String> {
        Self::sync_scoped(previous, ordinary, 0, &[], front.map(|(face, z)| (face, z, false)), cards, std::iter::empty(), |ordinary, front, cards, _| {
            let front: Vec<_> = front.iter().map(|&(face, z, _)| (face, z)).collect();
            publish(ordinary, &front, cards)
        })
    }

    pub(super) fn sync_scoped(previous: &mut Option<Self>, ordinary: impl Iterator<Item = ChatGlassSurface> + Clone,
        divider_count: usize, poses: &[(ChatGlassSurface, GlassPose)], normal_front: impl Iterator<Item = (ChatGlassSurface, f32, bool)> + Clone,
        cards: impl Iterator<Item = ChatGlassSurface> + Clone,
        transcript: impl Iterator<Item = (ChatGlassSurface, f32, bool)> + Clone,
        publish: impl FnOnce(&[ChatGlassSurface], &[(ChatGlassSurface, f32, bool)], &[ChatGlassSurface], &[(ChatGlassSurface, f32, bool)]) -> Result<bool, String>,
    ) -> Result<bool, String> {
        if previous.as_ref().is_some_and(|old| divider_count == old.divider_count && old.poses == poses
            && ordinary.clone().eq(old.ordinary.iter().copied())
            && normal_front.clone().eq(old.normal_front.iter().copied()) && cards.clone().eq(old.cards.iter().copied())
            && transcript.clone().eq(old.transcript.iter().copied())) { return Ok(false); }
        let ordinary = ordinary.collect::<Vec<_>>();
        let normal_front = normal_front.collect::<Vec<_>>();
        let cards = cards.collect::<Vec<_>>();
        let transcript = transcript.collect::<Vec<_>>();
        let changed = publish(&ordinary, &normal_front, &cards, &transcript)?;
        *previous = Some(Self { ordinary, divider_count, poses: poses.to_vec(), normal_front, cards, transcript });
        Ok(changed)
    }
}


#[derive(Debug, PartialEq, Eq)]
pub(super) struct GlassBudget {
    pub(super) marks: usize,
    pub(super) cards: usize,
    pub(super) bubbles: usize,
    pub(super) bases: usize,
    pub(super) raised: usize,
}

pub(super) fn glass_budget(fixed: usize, marks: usize, cards: usize, bubbles: usize, bases: usize, raised: usize) -> GlassBudget {
    let requested = [fixed, marks, cards, bubbles, bases, raised].into_iter()
        .fold(0usize, usize::saturating_add);
    if requested <= content_glass::MAX_LAYERS {
        // Every measured class fits: no parent/detail quota may drop a face.
        return GlassBudget { marks, cards, bubbles, bases, raised };
    }
    // Over-capacity fallback only: keep the original navigation reservations
    // and bounded parent/detail selection. Survivors retain prepaint order.
    let available = content_glass::MAX_LAYERS.saturating_sub(fixed);
    let marks = marks.min(available);
    let cards = cards.min(available - marks);
    let content = available - marks - cards;
    // Reserve up to half for Raised detail. Donate unused parent slots back
    // to Raised, but leave room for both Base and ordinary bubbles when possible.
    let parents = (content - raised.min(content / 2)).min(bases.saturating_add(bubbles));
    let bases = bases.min(parents - usize::from(parents > 1 && bubbles > 0));
    let bubbles = bubbles.min(parents - bases);
    let raised = raised.min(content - bases - bubbles);
    GlassBudget { marks, cards, bubbles, bases, raised }
}

pub(super) fn single_popup<const N: usize>(patches: [Option<ChatGlassSurface>; N]) -> Option<ChatGlassSurface> {
    let mut measured = patches.into_iter().flatten();
    let patch = measured.next()?;
    measured.next().is_none().then_some(patch)
}

/// GPUI measures deferred menus and then the tooltip before root paint.
/// Keep the full panel as the source when a smaller tooltip appears over it.
/// The tooltip still sits above the panel optically and is painted last.
#[derive(Clone, Default)]
pub(super) struct DeferredGlass {
    pub requests: crate::composer_view::RequestGlass,
    pub parent_menu: Rc<std::cell::Cell<Option<(ChatGlassSurface, GlassPose)>>>,
    pub menu: OverlayGlass,
    pub menu_pose: Rc<std::cell::Cell<GlassPose>>,
    pub tooltip: OverlayGlass,
    closing: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
}

impl DeferredGlass {
    pub fn clear(&self) {
        self.requests.face.set(None);
        self.parent_menu.set(None);
        self.menu.set(None);
        self.tooltip.set(None);
        self.closing.set(None);
    }

    pub fn owner(&self, popups: [Option<ChatGlassSurface>; 5]) -> Option<ChatGlassSurface> {
        // The request panel uses Lower, leaving Popup free even while it is open.
        self.menu.get().or_else(|| single_popup(popups)).or_else(|| self.tooltip.get())
    }

    pub fn layer(&self, corner: f32, menu: Option<GlassPose>) -> impl IntoElement + use<> {
        let face = if menu.is_some() { self.menu.clone() } else { self.tooltip.clone() };
        let pose = self.menu_pose.clone();
        let parent = self.parent_menu.clone();
        let stack = self.clone();
        canvas(move |bounds, window, _| {
            let measured = crate::chat_view::measure_local_glass(bounds, window, |w, h| corner.min(w.min(h) * 0.5));
            // A submenu takes the replay slot, but the parent still needs its own plate and material.
            if let Some(material) = menu {
                if measured.is_none() { return; }
                if let Some(previous) = face.get() { parent.set(Some((previous, pose.get()))); }
                pose.set(material);
            }
            face.set(measured);
        }, move |_, _, window, _| {
            if let Some(bounds) = stack.closing.take() {
                gpui_wgpu::paint_foreground_glass_barrier(window, bounds, true);
            } else if menu.is_none() && let Some(bounds) = stack.tooltip.get().and_then(popup_replay_bounds) {
                gpui_wgpu::paint_tooltip_cover(window, bounds);
            }
        }).absolute().inset_0().size_full()
    }
}

pub(super) fn foreground_faces(selected: Option<ChatGlassSurface>, popups: [Option<ChatGlassSurface>; 5],
    deferred: &DeferredGlass) -> [(Option<ChatGlassSurface>, f32); 10] {
    let [project, media, menu, preview, bottom] = popups;
    let mut faces = [(selected, 0.36), (project, 0.62), (media, 0.62), (menu, 0.62), (preview, 0.62), (bottom, 0.62),
        (deferred.requests.face.get(), 0.56), (deferred.parent_menu.get().map(|(face, _)| face), 0.62),
        (deferred.menu.get(), 0.62), (deferred.tooltip.get(), 0.68)];
    // The renderer takes the last descriptor as replay owner. Z, not packing
    // order, still puts the tooltip above the menu and its raised controls.
    if (deferred.tooltip.get().is_some() || deferred.requests.face.get().is_some()) && let Some(owner) = deferred.owner(popups)
        && let Some(index) = faces[1..].iter().position(|(face, _)| *face == Some(owner)) {
        let last = faces.len() - 1;
        faces.swap(index + 1, last);
    }
    faces
}

pub(super) use content_glass::visible_bounds as popup_replay_bounds;

pub(super) fn layout_foreground<const N: usize>(layers: &[(ChatGlassSurface, SurfaceLevel)], raised_limit: usize,
    overlays: [(Option<ChatGlassSurface>, f32); N],
) -> (impl Iterator<Item = (ChatGlassSurface, f32, bool)> + Clone + '_, impl Iterator<Item = (ChatGlassSurface, f32, bool)> + Clone + '_) {
    let raised = layers.iter().enumerate().filter_map(|(i, &(face, level))| level.depth().map(|z| (i, face, z, level)));
    let mut kept = Vec::new();
    let trim = raised_limit > 0 && raised.clone().count() > raised_limit;
    if trim {
        // Prefer larger visible faces to little inline fragments under pressure,
        // but emit the surviving faces in their original prepaint order.
        kept.extend(raised.clone().map(|(i, face, _, _)| (i, popup_replay_bounds(face).map_or(0., |bounds| {
            f32::from(bounds.size.width) * f32::from(bounds.size.height)
        }))));
        kept.select_nth_unstable_by(raised_limit, |(i, area), (j, other)| other.total_cmp(area).then(i.cmp(j)));
        kept.truncate(raised_limit);
        kept.sort_unstable_by_key(|&(i, _)| i);
    }
    let admitted = raised.filter(move |(i, _, _, _)| !trim || kept.binary_search_by_key(i, |&(j, _)| j).is_ok())
        .take(raised_limit);
    // Partition only after shared admission. The renderer packs transcript
    // before normal foreground, so the admitted popup stays the final suffix.
    let normal_front = admitted.clone().filter_map(|(_, face, z, level)| match level {
        SurfaceLevel::Raised | SurfaceLevel::SidebarOverlay | SurfaceLevel::RequestRaised | SurfaceLevel::PopupRaised => Some((face, z, false)),
        SurfaceLevel::BodyRaised => Some((face, z, true)),
        _ => None,
    }).chain(overlays.into_iter().filter_map(|(face, z)| face.map(|face| (face, z, false))));
    let transcript = admitted.filter_map(|(_, face, z, level)| match level {
        SurfaceLevel::TranscriptRaised => Some((face, z, false)),
        SurfaceLevel::BodyTranscriptRaised => Some((face, z, true)),
        _ => None,
    });
    (normal_front, transcript)
}

pub(super) struct ReplayBody {
    pub(super) child: AnyElement,
    pub(super) bar: TopbarState,
    pub(super) enabled: bool,
}

impl IntoElement for ReplayBody { type Element = Self; fn into_element(self) -> Self { self } }
impl gpui::Element for ReplayBody {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        {
            let mut bar = self.bar.borrow_mut();
            bar.replay_crop = None;
            bar.replay_body = self.enabled.then(|| bounds.intersect(&window.content_mask().bounds));
        }
        if self.enabled { content_glass::under_topbar(window, |window| { self.child.prepaint(window, cx); }); }
        else { self.child.prepaint(window, cx); }
    }
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        let crop = topbar_replay_bounds(&self.bar.borrow());
        self.bar.borrow_mut().replay_crop = crop;
        if let Some(crop) = crop {
            gpui_wgpu::paint_topbar_glass_body(window, crop, |window| self.child.paint(window, cx));
        } else { self.child.paint(window, cx); }
    }
}

fn topbar_replay_bounds(bar: &TopbarShared) -> Option<Bounds<Pixels>> {
    let body = bar.replay_body?;
    let surface = bar.glass?;
    let edge = px(surface.y + surface.height);
    let (l, t) = (body.left().max(px(surface.x)), body.top().max(px(surface.y)));
    let (r, b) = (body.right().min(px(surface.x + surface.width)), body.bottom().min(edge + px(16.)));
    (t < edge && l < r && t < b).then(|| Bounds::new(gpui::point(l, t), size(r - l, b - t)))
}

pub(super) fn popup_replay_barrier(glasses: [&OverlayGlass; 5], deferred: &DeferredGlass,
    bar: TopbarState, end: bool) -> impl IntoElement + use<> {
    let glasses = glasses.map(Rc::clone);
    let deferred = deferred.clone();
    canvas(|_, _, _| (), move |_, _, window, _| {
        let popups = glasses.each_ref().map(|glass| glass.get());
        if let Some(bounds) = deferred.owner(popups).and_then(popup_replay_bounds) {
            let late = deferred.menu.get().is_some() || single_popup(popups).is_none();
            if late && end { return; }
            let bounds = topbar_replay_bounds(&bar.borrow()).map_or(bounds, |crop| bounds.union(&crop));
            if late { deferred.closing.set(Some(bounds)); }
            gpui_wgpu::paint_foreground_glass_barrier(window, bounds, end);
        }
    }).absolute().inset_0().size_full()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pion_raytrace_lab::glass_surface::GlassSurface;

    #[test]
    fn topbar_replay_crops_full_glass_height_and_only_local_donors() {
        let height = crate::topbar::TOPBAR_HEIGHT;
        let glass = GlassSurface { x: 0., y: 0., width: 1280., height,
            viewport_width: 1280., viewport_height: 800., corner_radius: 0. };
        let body = |top, bottom| Bounds::new(gpui::point(px(416.), px(top)), size(px(864.), px(bottom - top)));
        let mut bar = TopbarShared { glass: Some(glass), replay_body: Some(body(0., 800.)), ..Default::default() };
        assert_eq!(topbar_replay_bounds(&bar), Some(body(0., height + 16.)));
        bar.replay_body = Some(body(3.5, height + 2.));
        assert_eq!(topbar_replay_bounds(&bar), bar.replay_body);
        bar.replay_body = Some(body(height, 800.));
        assert!(topbar_replay_bounds(&bar).is_none());
        bar.replay_body = None;
        assert!(topbar_replay_bounds(&bar).is_none());
    }

    #[test]
    fn ordinary_layout_tracks_geometry_clip_order_and_only_accepts_successful_publication() {
        let patch = ChatGlassSurface { surface: GlassSurface {
            x: 20., y: 20., width: 96., height: 40., corner_radius: 8., viewport_width: 256., viewport_height: 160.,
        }, clip: [0., 0., 256., 160.] };
        let moved = ChatGlassSurface { surface: GlassSurface { x: 32., ..patch.surface }, ..patch };
        let clipped = ChatGlassSurface { clip: [0., 0., 128., 160.], ..moved };
        let mut accepted = None;
        let mut admitted = Vec::new();
        // The first empty snapshot still retires the renderer's default layout.
        for (ordinary, changed) in [
            (vec![], true), (vec![], false), (vec![patch], true), (vec![patch], false),
            (vec![moved], true), (vec![clipped], true), (vec![patch, clipped], true),
            (vec![clipped, patch], true), (vec![clipped, patch], false),
        ] {
            assert_eq!(LayoutGlass::sync(&mut accepted, ordinary.iter().copied(), |items| {
                assert_eq!(items, ordinary.as_slice());
                admitted.push(items.to_vec());
                Ok(true)
            }).unwrap(), changed);
        }
        assert_eq!(admitted, [vec![], vec![patch], vec![moved], vec![clipped], vec![patch, clipped], vec![clipped, patch]]);
        assert!(LayoutGlass::sync(&mut accepted, std::iter::empty(), |_| Err("rejected".into())).is_err());
        assert_eq!(accepted.as_ref().unwrap().ordinary, [clipped, patch]);
        // A strip replacing an identically sized ordinary patch changes its optics.
        for (count, changed) in [(1, true), (1, false), (0, true)] {
            assert_eq!(LayoutGlass::sync_scoped(&mut accepted, [clipped, patch].into_iter(), count, &[],
                std::iter::empty(), std::iter::empty(), std::iter::empty(), |_, _, _, _| Ok(true)).unwrap(), changed);
        }
        // Effective renderer inputs may match even when the host snapshot changes.
        assert!(!LayoutGlass::sync(&mut accepted, std::iter::empty(), |items| {
            assert!(items.is_empty());
            Ok(false)
        }).unwrap());
        assert!(accepted.as_ref().unwrap().ordinary.is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn queue_rows_and_actions_stay_above_composer_in_back_to_front_order() {
        use crate::backend_interactions::{InteractionPanel, QueueButtons, QueueDetail, QueueDrawer, QueueRow, WorkspaceAction, WorkspaceControls};
        use gpui::{AnyWindowHandle, Context, Entity, Render, WindowOptions, div, point};

        struct Drawer(Entity<InteractionPanel>, content_glass::Frame);
        impl Render for Drawer {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let child = div().size_full().child(QueueDrawer { panel: self.0.clone(), interactive: true });
                content_glass::collect(ReplayBody {
                    child: child.into_any_element(), bar: TopbarState::default(), enabled: true,
                }, self.1.clone(), true)
            }
        }

        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            content_glass::install(cx);
            let frame = content_glass::Frame::default();
            let bounds = Bounds::new(point(px(0.), px(0.)), size(px(720.), px(300.)));
            let options = WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() };
            let win = cx.open_window(options, |window, cx| {
                let panel = cx.new(|cx| InteractionPanel::new(window, cx));
                cx.new(|_| Drawer(panel, frame.clone()))
            }).unwrap();
            let panel = win.read_with(cx, |drawer, _| drawer.0.clone()).unwrap();
            let ready = QueueButtons { send: Some(1), edit: Some(2), remove: Some(3) };
            let mut original = None;
            for slots in [ready, QueueButtons { edit: None, ..ready }, QueueButtons::default(), ready] {
                panel.update(cx, |panel, cx| panel.set_controls(Some(WorkspaceControls {
                    revision: 1, auth_revision: 0, history_pending: false,
                    model_label: None, model_actions_enabled: false, model_choices_enabled: false,
                    resume_label: None, auth_label: None, auth_text: None,
                    queue_detail: Some(QueueDetail { status: None, notice: None, rows: vec![
                        QueueRow { line: "一条很长的队列消息，输入文字和组字时应保持原有的换行位置。".repeat(3).into(),
                            buttons: Some(slots), ..Default::default() },
                        QueueRow { line: "只读".into(), ..Default::default() },
                    ] }),
                    actions: vec![(WorkspaceAction::RecoverQueueEdit(4), "取回编辑".into())],
                }), cx));
                AnyWindowHandle::from(win).update(cx, |_, window, cx| {
                    window.draw(cx).clear(cx);
                    let snapshot = frame.borrow();
                    let faces = &snapshot.surfaces;
                    assert!(faces.iter().all(|(_, level)| *level == SurfaceLevel::Raised));
                    // Recovery, local plate with three inlays, then the read-only plate.
                    assert_eq!(faces.iter().map(|(face, _)| face.surface.corner_radius).collect::<Vec<_>>(),
                        [8., 12., 8., 8., 8., 12.]);
                    assert_eq!(faces, original.get_or_insert_with(|| faces.clone()));
                }).unwrap();
            }
            cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
        });
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn tooltip_keeps_the_underlying_panel_replay_and_its_own_sharp_label() {
        use gpui::{AnyTooltip, AnyWindowHandle, Context, Entity, Render, WindowOptions, div, point};
        struct Tip(DeferredGlass);
        impl Render for Tip {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let tip = self.0.clone();
                gpui_base::Tooltip::new("tip").relative().w(px(132.)).h(px(38.))
                    .child(tip.layer(11., None))
                    .child(canvas(|_, _, _| (), move |_, _, _, _| {
                        assert!(tip.closing.get().is_none(), "tooltip label must stay sharp");
                    }).size_full())
            }
        }
        struct Probe { tip: Entity<Tip>, show: bool, menu: bool, sub: bool, dialog: OverlayGlass }
        impl Render for Probe {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let tip = self.tip.read(cx).0.clone();
                tip.clear();
                let bar = TopbarState::default();
                let view = self.tip.clone();
                let show = self.show;
                let menu = self.menu;
                let stack = tip.clone();
                let submenu = tip.clone();
                let empty = OverlayGlass::default();
                div().relative().size_full()
                    .child(popup_replay_barrier([&self.dialog, &empty, &empty, &empty, &empty], &tip, bar.clone(), false))
                    .child(popup_replay_barrier([&self.dialog, &empty, &empty, &empty, &empty], &tip, bar, true))
                    .child(canvas(move |_, window, _| {
                        if show {
                            window.set_tooltip(AnyTooltip { view: view.clone().into(),
                                mouse_position: point(px(35.), px(44.)),
                                check_visible_and_update: Rc::new(|_, _, _| true) });
                        }
                    }, move |_, _, _, _| {
                        assert_eq!(tip.closing.get().is_some(), menu, "a tooltip alone must not take the dialog source");
                    }).size_full())
                    .when(menu, |d| d.child(gpui::deferred(gpui::anchored()
                        .position(point(px(30.), px(40.))).snap_to_window().child(div().relative().w(px(192.)).h(px(52.))
                        .child(stack.layer(16., Some(GlassPose::default().context_menu())))
                        .child(canvas(|_, _, _| (), move |_, _, _, _| {
                            assert!(stack.closing.get().is_none(), "menu closes replay before its label");
                        }).size_full())))))
                    .when(self.sub, |d| d.child(gpui::deferred(gpui::anchored()
                        .position(point(px(230.), px(40.))).child(div().relative().w(px(166.)).h(px(76.))
                        .child(submenu.layer(16., Some(GlassPose::default().context_menu())))))))
            }
        }
        gpui_platform::headless().run(|cx| {
            let tip = DeferredGlass::default();
            let dialog = ChatGlassSurface { surface: GlassSurface {
                x: 8., y: 20., width: 240., height: 150., viewport_width: 640., viewport_height: 480., corner_radius: 12.,
            }, clip: [0., 0., 640., 480.] };
            let bounds = Bounds::new(point(px(0.), px(0.)), size(px(640.), px(480.)));
            let options = WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() };
            let win = cx.open_window(options, |_, cx| {
                let view = cx.new(|_| Tip(tip.clone()));
                cx.new(|_| Probe { tip: view, show: true, menu: true, sub: false, dialog: Rc::new(std::cell::Cell::new(Some(dialog))) })
            }).unwrap();
            AnyWindowHandle::from(win).update(cx, |root, window, cx| {
                window.draw(cx).clear(cx);
                let face = tip.tooltip.get().unwrap();
                assert_eq!((face.surface.width, face.surface.height, face.surface.corner_radius), (132., 38., 11.));
                let overlays = [Some(dialog), None, None, None, None];
                assert_eq!(tip.owner(overlays), tip.menu.get());
                assert_eq!(tip.owner([None; 5]), tip.menu.get());
                let (normal, _) = layout_foreground(&[], 0, foreground_faces(None, overlays, &tip));
                let menu = tip.menu.get().unwrap();
                assert_eq!(menu.surface.corner_radius, 16.);
                assert_eq!(normal.collect::<Vec<_>>(), [(dialog, 0.62, false), (face, 0.68, false), (menu, 0.62, false)]);
                assert!(tip.closing.get().is_none());
                let root = root.downcast::<Probe>().ok().unwrap();
                root.update(cx, |probe, cx| { probe.sub = true; cx.notify(); });
                window.draw(cx).clear(cx);
                let sub = tip.menu.get().unwrap();
                assert_eq!(sub.surface.width, 166.);
                assert_eq!(tip.parent_menu.get(), Some((menu, GlassPose::default().context_menu())));
                let (normal, _) = layout_foreground(&[], 0, foreground_faces(None, overlays, &tip));
                assert_eq!(normal.collect::<Vec<_>>(), [(dialog, 0.62, false), (menu, 0.62, false),
                    (face, 0.68, false), (sub, 0.62, false)]);
                root.update(cx, |probe, cx| { probe.sub = false; probe.show = false; cx.notify(); });
                window.draw(cx).clear(cx);
                assert_eq!(tip.parent_menu.get(), None);
                assert_eq!(tip.tooltip.get(), None);
                assert_eq!(tip.owner(overlays), Some(menu));
                assert!(tip.closing.get().is_none());
                root.update(cx, |probe, cx| { probe.menu = false; cx.notify(); });
                window.draw(cx).clear(cx);
                assert_eq!(tip.menu.get(), None);
                assert_eq!(tip.owner(overlays), Some(dialog));
                root.update(cx, |probe, cx| { probe.show = true; cx.notify(); });
                window.draw(cx).clear(cx);
                assert_eq!(tip.owner(overlays), Some(dialog));
                assert_eq!(tip.owner([None; 5]), Some(face));
                let (normal, _) = layout_foreground(&[], 0, foreground_faces(None, overlays, &tip));
                assert_eq!(normal.last(), Some((dialog, 0.62, false)));
            }).unwrap();
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }

    #[test]
    fn request_layer_keeps_transcript_under_session_and_deferred_menus() {
        let stack = DeferredGlass::default();
        let face = |y| ChatGlassSurface { surface: GlassSurface {
            x: 160., y, width: 580., height: 260., corner_radius: 18., viewport_width: 900., viewport_height: 680.,
        }, clip: [0., 91., 900., 620.] };
        let request = face(240.);
        stack.requests.face.set(Some(request));
        let composer = Bounds::new(gpui::point(px(80.), px(508.)), size(px(740.), px(112.)));
        let lower = stack.requests.transcript_bounds(composer);
        assert_eq!(lower, Bounds::new(gpui::point(px(80.), px(240.)), size(px(740.), px(380.))));
        assert_eq!(stack.owner([None; 5]), None);
        let menu = face(130.);
        let tip = face(210.);
        stack.tooltip.set(Some(tip));
        assert_eq!(stack.owner([None; 5]), Some(tip));
        let actions = [(face(310.), SurfaceLevel::RequestRaised), (face(140.), SurfaceLevel::PopupRaised)];
        for deferred in [false, true] {
            let mut overlays = [None; 5];
            if deferred { stack.menu.set(Some(menu)); } else { overlays[2] = Some(menu); }
            assert_eq!(stack.owner(overlays), Some(menu));
            assert_eq!(stack.requests.transcript_bounds(composer), lower);
            let (normal, _) = layout_foreground(&actions, 2, foreground_faces(None, overlays, &stack));
            let layers: Vec<_> = normal.collect();
            assert_eq!(layers.last(), Some(&(menu, 0.62, false)));
            let depth = |face| layers.iter().find(|p| p.0 == face).unwrap().1;
            assert!(depth(request) < depth(actions[0].0) && depth(actions[0].0) < depth(menu));
            assert!(depth(menu) < depth(actions[1].0) && depth(actions[1].0) < depth(tip));
        }
        stack.clear();
        assert_eq!(stack.requests.transcript_bounds(composer), composer);
    }

    #[test]
    fn return_button_owns_a_round_popup_above_body_glass() {
        let button = ChatGlassSurface { surface: GlassSurface {
            x: 738., y: 490., width: 44., height: 44., corner_radius: 22., viewport_width: 900., viewport_height: 680.,
        }, clip: [0., 91., 900., 620.] };
        let overlays = [None, None, None, None, Some(button)];
        assert_eq!(single_popup(overlays), Some(button));
        let layers = [(button, SurfaceLevel::BodyRaised)];
        let (normal, _) = layout_foreground(&layers, 1, foreground_faces(None, overlays, &DeferredGlass::default()));
        let faces = normal.collect::<Vec<_>>();
        assert_eq!(faces.len(), 2);
        assert!(faces[0].1 < faces[1].1);
        assert_eq!(faces[1], (button, 0.62, false));
        assert_eq!(popup_replay_bounds(button).unwrap().size, size(px(44.), px(44.)));
    }

    #[test]
    fn history_preview_is_the_sole_popup_at_foreground_depth() {
        let preview = ChatGlassSurface { surface: GlassSurface {
            x: 66., y: 120., width: 280., height: 112., corner_radius: 6., viewport_width: 900., viewport_height: 680.,
        }, clip: [0., 91., 900., 620.] };
        let overlays = [None, None, None, Some(preview), None];
        assert_eq!(single_popup(overlays), Some(preview));
        let front = foreground_faces(None, overlays, &DeferredGlass::default());
        assert_eq!(front[4], (Some(preview), 0.62));
        let (normal, transcript) = layout_foreground(&[], 0, front);
        assert_eq!(normal.collect::<Vec<_>>(), vec![(preview, 0.62, false)]);
        assert_eq!(transcript.count(), 0);
        let crop = popup_replay_bounds(preview).unwrap();
        assert_eq!((crop.left(), crop.top(), crop.right(), crop.bottom()), (px(66.), px(120.), px(346.), px(232.)));
        assert_eq!(single_popup([Some(preview), None, None, Some(preview)]), None);
    }

    #[test]
    fn popup_geometry_keeps_foreground_depth_without_a_unique_replay_and_keeps_its_clip() {
        let slash = ChatGlassSurface { surface: GlassSurface {
            x: 20., y: 20., width: 120., height: 78., corner_radius: 16., viewport_width: 256., viewport_height: 160.,
        }, clip: [32.25, 24.5, 160., 110.] };
        let menu = ChatGlassSurface { clip: [0., 0., 128., 160.], ..slash };
        let overlays = [Some(slash), None, None, None, None];
        assert_eq!(single_popup(overlays), Some(slash));
        let front = foreground_faces(None, overlays, &DeferredGlass::default());
        assert_eq!(front.iter().filter(|(face, _)| face.is_some()).count(), 1);
        assert_eq!(front[1], (Some(slash), 0.62));
        let crop = popup_replay_bounds(slash).unwrap();
        assert_eq!((crop.left(), crop.top(), crop.right(), crop.bottom()), (px(32.25), px(24.5), px(140.), px(98.)));
        assert!(popup_replay_bounds(ChatGlassSurface { clip: [140., 0., 256., 160.], ..slash }).is_none());

        let conflict = [Some(slash), None, Some(menu), None, None];
        assert_eq!(single_popup(conflict), None);
        let front = foreground_faces(Some(slash), conflict, &DeferredGlass::default());
        assert_eq!(front[0], (Some(slash), 0.36));
        assert_eq!(front[1], (Some(slash), 0.62));
        assert_eq!(front[3], (Some(menu), 0.62));
        assert_eq!(front.iter().filter(|(face, _)| face.is_some()).count(), 3);
        // With no popup, the caller can fall through to the Composer source.
        assert_eq!(single_popup([None; 4]), None);
        assert_eq!(single_popup([None, None, None, Some(menu)]), Some(menu));
    }

    #[test]
    fn content_glass_budget_admits_all_classes_through_shared_capacity() {
        assert_eq!(content_glass::MAX_LAYERS, 256);
        assert_eq!(glass_budget(3, 18, 36, 40, 2, 64),
            GlassBudget { marks: 18, cards: 36, bubbles: 40, bases: 2, raised: 64 });
        // Strongly uneven parent/detail mixes still fit in their entirety.
        for (bases, raised) in [(1, 192), (192, 1), (0, 193), (193, 0)] {
            let budget = glass_budget(3, 18, 36, 6, bases, raised);
            assert_eq!(budget, GlassBudget { marks: 18, cards: 36, bubbles: 6, bases, raised });
            assert_eq!(3 + budget.marks + budget.cards + budget.bubbles + budget.bases + budget.raised,
                content_glass::MAX_LAYERS);
        }
    }

    #[test]
    fn over_capacity_fallback_remains_bounded_without_claiming_complete_admission() {
        let capacity = content_glass::MAX_LAYERS;
        assert_eq!(glass_budget(3, capacity, capacity, 1, 1, capacity),
            GlassBudget { marks: capacity - 3, cards: 0, bubbles: 0, bases: 0, raised: 0 });
        let budget = glass_budget(3, 18, 36, capacity, 2, capacity);
        assert_eq!(budget, GlassBudget { marks: 18, cards: 36, bubbles: 98, bases: 2, raised: 99 });
        assert_eq!(3 + budget.marks + budget.cards + budget.bubbles + budget.bases + budget.raised, capacity);
    }

    #[test]
    fn scrolling_visible_code_keeps_background_with_navigation_and_parent_faces() {
        let patch = |y, height| ChatGlassSurface { surface: GlassSurface {
            x: 500., y, width: 480., height, corner_radius: 8., viewport_width: 1200., viewport_height: 800.,
        }, clip: [420., 91., 1200., 700.] };
        // The old 64-slot navigation reservation removed one visible block.
        // Both bubbles and both code blocks now fit and retain their scope/clip.
        let budget = glass_budget(2, 40, 20, 2, 0, 2);
        assert_eq!(budget, GlassBudget { marks: 40, cards: 20, bubbles: 2, bases: 0, raised: 2 });
        for offset in [0., -150., -250.] {
            let layers = [(patch(100. + offset, 300.), SurfaceLevel::TranscriptRaised),
                (patch(420. + offset, 300.), SurfaceLevel::TranscriptRaised)];
            assert!(layers.iter().all(|(face, _)| popup_replay_bounds(*face).is_some()),
                "both original code blocks still intersect the actual viewport");
            let (normal, transcript) = layout_foreground(&layers, budget.raised, [(None, 0.); 4]);
            assert_eq!(normal.count(), 0);
            let admitted: Vec<_> = transcript.collect();
            assert_eq!(admitted, layers.map(|(face, _)| (face, 0.36, false)),
                "scrolling preserves both measured backgrounds in their original order");
        }
        assert_eq!(glass_budget(2, 36, 20, 2, 0, 2).raised, 2,
            "the same transcript is complete when four fewer rail marks are present");
    }

    #[test]
    fn project_buttons_sit_between_the_frosted_dialog_and_its_tooltip() {
        let dialog = ChatGlassSurface { surface: GlassSurface {
            x: 20., y: 20., width: 120., height: 78., corner_radius: 8., viewport_width: 256., viewport_height: 160.,
        }, clip: [0., 0., 256., 160.] };
        let row = ChatGlassSurface { clip: [20., 20., 120., 60.], ..dialog };
        let levels = [(row, SurfaceLevel::PopupRaised)];
        let overlays = foreground_faces(None, [Some(dialog), None, None, None, None], &DeferredGlass::default());
        let (front, _) = layout_foreground(&levels, 1, overlays);
        assert_eq!(front.collect::<Vec<_>>(), [(row, 0.65, false), (dialog, 0.62, false)]);
    }

    #[test]
    fn submitted_raised_faces_count_toward_replay_without_replacing_the_popup_suffix() {
        let base = ChatGlassSurface { surface: GlassSurface {
            x: 20., y: 20., width: 120., height: 78., corner_radius: 8., viewport_width: 256., viewport_height: 160.,
        }, clip: [0., 0., 256., 160.] };
        let fragment = ChatGlassSurface { clip: [20., 20., 24., 32.], ..base };
        let panel = ChatGlassSurface { clip: [20., 20., 110., 68.], ..base };
        let card = ChatGlassSurface { clip: [20., 20., 132., 83.], ..base };
        let layers = [(fragment, SurfaceLevel::TranscriptRaised), (base, SurfaceLevel::Base),
            (panel, SurfaceLevel::BodyRaised), (card, SurfaceLevel::BodyTranscriptRaised)];
        let legacy = foreground_faces(Some(fragment), [None, Some(base), None, None, None], &DeferredGlass::default());
        let fixed = legacy.iter().filter(|(face, _)| face.is_some()).count();
        let budget = glass_budget(fixed, content_glass::MAX_LAYERS - 5, 0, 0, 1, 3);
        assert_eq!(budget.raised, 2);
        let mut accepted = None;
        let complete = glass_budget(fixed, content_glass::MAX_LAYERS - 6, 0, 0, 1, 3);
        assert_eq!(complete.raised, 3);
        for (layers, limit, expected_normal, expected_transcript) in [
            (&layers[..], complete.raised, &[(panel, 0.36, true), (fragment, 0.36, false), (base, 0.62, false)][..],
                &[(fragment, 0.36, false), (card, 0.36, true)][..]),
            (&layers[..], budget.raised, &[(panel, 0.36, true), (fragment, 0.36, false), (base, 0.62, false)][..], &[(card, 0.36, true)][..]),
            (&[][..], 0, &[(fragment, 0.36, false), (base, 0.62, false)][..], &[][..]),
        ] {
            let (normal, transcript) = layout_foreground(layers, limit, legacy);
            assert!(LayoutGlass::sync_scoped(&mut accepted, std::iter::empty(), 0, &[], normal, std::iter::empty(), transcript,
                |_, normal, _, transcript| {
                    assert_eq!(normal.len() + transcript.len(), fixed + limit);
                    assert_eq!(normal, expected_normal);
                    assert_eq!(transcript, expected_transcript);
                    assert_eq!(normal.last(), Some(&(base, 0.62, false)), "popup remains the renderer's final foreground slot");
                    Ok(true)
                }).unwrap());
        }
    }

    #[test]
    fn changing_only_raised_scope_invalidates_layout_cache() {
        let patch = ChatGlassSurface { surface: GlassSurface {
            x: 20., y: 20., width: 96., height: 40., corner_radius: 8., viewport_width: 256., viewport_height: 160.,
        }, clip: [0., 0., 256., 160.] };
        let item = [(patch, 0.36, true)];
        let normal_item = [(patch, 0.36, false)];
        let body_item = [(patch, 0.36, true)];
        let mut accepted = None;
        for (normal, transcript, changed) in [
            (&[][..], &[][..], true), (&normal_item[..], &[][..], true), (&body_item[..], &[][..], true), (&[][..], &item[..], true),
            (&[][..], &item[..], false), (&[][..], &[][..], true), (&[][..], &[][..], false),
        ] {
            let mut published = false;
            assert_eq!(LayoutGlass::sync_scoped(&mut accepted, std::iter::empty(), 0, &[], normal.iter().copied(), std::iter::empty(),
                transcript.iter().copied(), |_, n, _, t| {
                    assert_eq!((n, t), (normal, transcript));
                    published = true;
                    Ok(true)
                }).unwrap(), changed);
            assert_eq!(published, changed);
        }
    }

    #[test]
    fn oneiron_card_snapshots_retire_without_disturbing_other_glass() {
        let patch = ChatGlassSurface { surface: GlassSurface {
            x: 20., y: 20., width: 96., height: 40., corner_radius: 0., viewport_width: 256., viewport_height: 160.,
        }, clip: [0., 0., 256., 160.] };
        let moved = ChatGlassSurface { clip: [0., 32., 128., 160.], ..patch };
        let mut accepted = None;
        for (cards, changed) in [(&[patch][..], true), (&[patch][..], false), (&[moved][..], true), (&[][..], true), (&[][..], false)] {
            assert_eq!(LayoutGlass::sync_depth(&mut accepted, [patch].into_iter(), [(moved, 0.62)].into_iter(),
                cards.iter().copied(), |ordinary, front, admitted| {
                    assert_eq!(ordinary, [patch]);
                    assert_eq!(front, [(moved, 0.62)]);
                    assert_eq!(admitted, cards);
                    Ok(true)
                }).unwrap(), changed);
        }
        assert!(accepted.unwrap().cards.is_empty());
    }
}
