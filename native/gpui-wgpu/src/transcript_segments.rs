//! Segment the sharp foreground at the actual scene markers before replay culling.
use gpui::Scene;

/// Split at actual sorted Scene marker quads, before culling any drawing.
/// Each segment retires its delta once: Lower takes the union of source 1/2,
/// including while nested in Topbar. Sidebar shares digit 1, with its own
/// end marker before the panel's labels. Chrome following each scope stays sharp.
/// This also works when only Popup was admitted; no admitted-source slot is guessed.
pub(crate) fn composited_segments(
    scene: &Scene, outer: [usize; 2], retired: u32,
) -> anyhow::Result<Vec<([usize; 2], u32)>> {
    use super::{BEGIN, END, SIDEBAR_BEGIN, SIDEBAR_END, TOPBAR_BEGIN, TOPBAR_END};
    let mut scopes = Vec::new();
    for (tags, mask) in [
        ([BEGIN, END], retired & 3),
        ([TOPBAR_BEGIN, TOPBAR_END], retired & 2),
        ([SIDEBAR_BEGIN, SIDEBAR_END], retired & 1),
    ] {
        if mask == 0 { continue; }
        let mut pair = [None; 2];
        for (i, quad) in scene.quads.iter().enumerate() {
            if quad.background.as_solid() != Some(BEGIN) { continue; }
            let Some(slot) = tags.iter().position(|tag| *tag == quad.border_color) else { continue; };
            anyhow::ensure!(quad.border_widths == Default::default() && pair[slot].replace(i).is_none(),
                "ambiguous composited replay markers");
        }
        if pair == [None, None] { continue; }
        let [Some(begin), Some(end)] = pair else { anyhow::bail!("incomplete composited replay markers"); };
        let (a, b) = (&scene.quads[begin], &scene.quads[end]);
        anyhow::ensure!(begin < end && a.order < b.order && a.bounds == b.bounds
            && !a.bounds.intersect(&a.content_mask.bounds).is_empty()
            && !b.bounds.intersect(&b.content_mask.bounds).is_empty(), "invalid composited replay markers");
        scopes.push(([begin, end], mask));
    }
    Ok(segment_scopes(outer, &scopes))
}

fn segment_scopes(outer: [usize; 2], scopes: &[([usize; 2], u32)]) -> Vec<([usize; 2], u32)> {
    let [begin, end] = outer;
    let mut boundaries = vec![begin, end];
    for (pair, _) in scopes {
        boundaries.extend(pair.iter().copied().filter(|i| begin < *i && *i < end));
    }
    boundaries.sort_unstable();
    boundaries.dedup();
    boundaries.windows(2).map(|w| {
        let lower = scopes.iter().filter(|([a, b], _)| *a <= w[0] && w[0] < *b)
            .fold(0, |mask, (_, active)| mask | active);
        ([w[0], w[1]], lower)
    }).collect()
}

#[cfg(test)]
mod event_tests {
    use super::*;
    #[test]
    fn scene_events_keep_original_markers_and_reject_ambiguity() {
        let (mut scene, span) = super::super::tests::overlapping_sources_scene(false);
        let outer = span.crops[2].as_ref().unwrap().barriers;
        assert_eq!(composited_segments(&scene, outer, 3).unwrap(),
            vec![([0, 1], 0), ([1, 2], 2), ([2, 4], 3), ([4, 6], 2), ([6, 8], 0)]);
        assert_eq!(composited_segments(&scene, outer, 1).unwrap(),
            vec![([0, 2], 0), ([2, 4], 1), ([4, 8], 0)]);
        // Re-tagging another real quad as a begin makes the Scene ambiguous.
        scene.quads[3].background = scene.quads[2].background;
        scene.quads[3].border_color = scene.quads[2].border_color;
        assert!(composited_segments(&scene, outer, 3).is_err());
        let (mut scene, _) = super::super::tests::overlapping_sources_scene(false);
        scene.quads[4].border_color = Default::default();
        assert!(composited_segments(&scene, outer, 3).is_err());
    }

    #[test]
    fn nesting_splits_once_and_preserves_chrome() {
        assert_eq!(segment_scopes([0, 12], &[([1, 8], 2), ([2, 5], 3)]),
            vec![([0, 1], 0), ([1, 2], 2), ([2, 5], 3), ([5, 8], 2), ([8, 12], 0)]);
        assert_eq!(segment_scopes([3, 12], &[([1, 8], 2), ([2, 5], 3)]),
            vec![([3, 5], 3), ([5, 8], 2), ([8, 12], 0)]);
        assert_eq!(segment_scopes([0, 12], &[]), vec![([0, 12], 0)]);
    }
}
