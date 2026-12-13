//! Ordered glass layout snapshots, descriptor admission, and same-frame replay bounds.
use std::rc::Rc;
use gpui::{AnyElement, App, Bounds, ElementId, GlobalElementId, InspectorElementId, LayoutId, Pixels, Window,
    canvas, prelude::*, px, size};
use pion_raytrace_lab::glass_surface::ChatGlassSurface;
use crate::{chat_view::OverlayGlass, controls::content_glass::{self, SurfaceLevel}, topbar::{TopbarShared, TopbarState}};

pub(super) struct LayoutGlass {
    ordinary: Vec<ChatGlassSurface>,
    divider_count: usize,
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
        Self::sync_scoped(previous, ordinary, 0, front.map(|(face, z)| (face, z, false)), cards, std::iter::empty(), |ordinary, front, cards, _| {
            let front: Vec<_> = front.iter().map(|&(face, z, _)| (face, z)).collect();
            publish(ordinary, &front, cards)
        })
    }

    pub(super) fn sync_scoped(previous: &mut Option<Self>, ordinary: impl Iterator<Item = ChatGlassSurface> + Clone,
        divider_count: usize, normal_front: impl Iterator<Item = (ChatGlassSurface, f32, bool)> + Clone,
        cards: impl Iterator<Item = ChatGlassSurface> + Clone,
        transcript: impl Iterator<Item = (ChatGlassSurface, f32, bool)> + Clone,
        publish: impl FnOnce(&[ChatGlassSurface], &[(ChatGlassSurface, f32, bool)], &[ChatGlassSurface], &[(ChatGlassSurface, f32, bool)]) -> Result<bool, String>,
    ) -> Result<bool, String> {
        if previous.as_ref().is_some_and(|old| divider_count == old.divider_count
            && ordinary.clone().eq(old.ordinary.iter().copied())
            && normal_front.clone().eq(old.normal_front.iter().copied()) && cards.clone().eq(old.cards.iter().copied())
            && transcript.clone().eq(old.transcript.iter().copied())) { return Ok(false); }
        let ordinary = ordinary.collect::<Vec<_>>();
        let normal_front = normal_front.collect::<Vec<_>>();
        let cards = cards.collect::<Vec<_>>();
        let transcript = transcript.collect::<Vec<_>>();
        let changed = publish(&ordinary, &normal_front, &cards, &transcript)?;
        *previous = Some(Self { ordinary, divider_count, normal_front, cards, transcript });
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

pub(super) fn foreground_faces(selected: Option<ChatGlassSurface>, popups: [Option<ChatGlassSurface>; 5]) -> [(Option<ChatGlassSurface>, f32); 6] {
    let [project, media, menu, preview, bottom] = popups;
    [(selected, 0.36), (project, 0.62), (media, 0.62), (menu, 0.62), (preview, 0.62), (bottom, 0.62)]
}

pub(super) fn popup_replay_bounds(patch: ChatGlassSurface) -> Option<Bounds<Pixels>> {
    let s = patch.surface;
    let [l, t, r, b] = patch.clip;
    let (x, y) = (s.x.max(l), s.y.max(t));
    let (w, h) = ((s.x + s.width).min(r) - x, (s.y + s.height).min(b) - y);
    (w > 0. && h > 0.).then(|| Bounds::new(gpui::point(px(x), px(y)), size(px(w), px(h))))
}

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
        SurfaceLevel::Raised => Some((face, z, false)),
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

pub(super) fn popup_replay_barrier<const N: usize>(glasses: [&OverlayGlass; N], bar: TopbarState, end: bool) -> impl IntoElement + use<N> {
    let glasses = glasses.map(Rc::clone);
    canvas(|_, _, _| (), move |_, _, window, _| {
        // Prepaint has measured the popup by the time either barrier paints.
        // The opening marker selects the same sole measured popup as optics.
        if let Some(bounds) = single_popup(glasses.each_ref().map(|glass| glass.get())).and_then(popup_replay_bounds) {
            let bounds = topbar_replay_bounds(&bar.borrow()).map_or(bounds, |crop| bounds.union(&crop));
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
            assert_eq!(LayoutGlass::sync_scoped(&mut accepted, [clipped, patch].into_iter(), count,
                std::iter::empty(), std::iter::empty(), std::iter::empty(), |_, _, _, _| Ok(true)).unwrap(), changed);
        }
        // Effective renderer inputs may match even when the host snapshot changes.
        assert!(!LayoutGlass::sync(&mut accepted, std::iter::empty(), |items| {
            assert!(items.is_empty());
            Ok(false)
        }).unwrap());
        assert!(accepted.as_ref().unwrap().ordinary.is_empty());
    }

    #[test]
    fn return_button_owns_a_round_popup_above_body_glass() {
        let button = ChatGlassSurface { surface: GlassSurface {
            x: 738., y: 490., width: 44., height: 44., corner_radius: 22., viewport_width: 900., viewport_height: 680.,
        }, clip: [0., 91., 900., 620.] };
        let overlays = [None, None, None, None, Some(button)];
        assert_eq!(single_popup(overlays), Some(button));
        let layers = [(button, SurfaceLevel::BodyRaised)];
        let (normal, _) = layout_foreground(&layers, 1, foreground_faces(None, overlays));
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
        let front = foreground_faces(None, overlays);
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
        let front = foreground_faces(None, overlays);
        assert_eq!(front.iter().filter(|(face, _)| face.is_some()).count(), 1);
        assert_eq!(front[1], (Some(slash), 0.62));
        let crop = popup_replay_bounds(slash).unwrap();
        assert_eq!((crop.left(), crop.top(), crop.right(), crop.bottom()), (px(32.25), px(24.5), px(140.), px(98.)));
        assert!(popup_replay_bounds(ChatGlassSurface { clip: [140., 0., 256., 160.], ..slash }).is_none());

        let conflict = [Some(slash), None, Some(menu), None, None];
        assert_eq!(single_popup(conflict), None);
        let front = foreground_faces(Some(slash), conflict);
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
    fn submitted_raised_faces_count_toward_replay_without_replacing_the_popup_suffix() {
        let base = ChatGlassSurface { surface: GlassSurface {
            x: 20., y: 20., width: 120., height: 78., corner_radius: 8., viewport_width: 256., viewport_height: 160.,
        }, clip: [0., 0., 256., 160.] };
        let fragment = ChatGlassSurface { clip: [20., 20., 24., 32.], ..base };
        let panel = ChatGlassSurface { clip: [20., 20., 110., 68.], ..base };
        let card = ChatGlassSurface { clip: [20., 20., 132., 83.], ..base };
        let layers = [(fragment, SurfaceLevel::TranscriptRaised), (base, SurfaceLevel::Base),
            (panel, SurfaceLevel::BodyRaised), (card, SurfaceLevel::BodyTranscriptRaised)];
        let legacy = foreground_faces(Some(fragment), [None, Some(base), None, None, None]);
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
            assert!(LayoutGlass::sync_scoped(&mut accepted, std::iter::empty(), 0, normal, std::iter::empty(), transcript,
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
            assert_eq!(LayoutGlass::sync_scoped(&mut accepted, std::iter::empty(), 0, normal.iter().copied(), std::iter::empty(),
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
