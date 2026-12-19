//! Reading anchors, turn samples and snapped placement trials on a measured row window.

use gpui::{Bounds, Pixels, Window, px};

use super::{BackendHistoryRows, HistoryEdge, HistoryLayouts, HistoryPlacement, HistoryReadingPlacementResult,
    HistoryRowsAt, HistoryTurnSample, MeasuredRows, MergePlacement, ReadingRelay, history_row_intersects,
    history_row_relative_y};

impl BackendHistoryRows {
    pub(super) fn measure_rows(&self, rows_at: HistoryRowsAt<'_>, viewport: Bounds<Pixels>, clip: Bounds<Pixels>,
        collect_merge_rows: bool,
    ) -> MeasuredRows {
        let (mut top, mut bottom) = (None, None);
        let mut any_visible = false;
        let mut merge_rows = Vec::new();
        let reference = self.reading_reference(viewport);
        for (i, y) in rows_at.visible_exact(reference, clip) {
            let entry = &self.rows[i];
            any_visible = true;
            if let Some(id) = entry.sdk_id.as_deref().filter(|id| !id.is_empty()) {
                top.get_or_insert((id, y));
                bottom = Some((id, y));
            }
            if collect_merge_rows && f32::from(y).is_finite()
                && let Some(key) = entry.merge_key() && self.merge_index.unique(key).is_some()
            {
                merge_rows.push((key, y));
            }
        }
        let anchor = any_visible.then(|| self.reading_anchor(rows_at, reference)).flatten();
        let owned = |(id, y): (&str, Pixels)| (id.to_owned(), y);
        MeasuredRows { top: top.map(owned), bottom: bottom.map(owned), anchor: anchor.map(owned), any_visible, merge_rows }
    }

    pub(in crate::chat_view::history_rows) fn reading_turn(&self, rows: HistoryRowsAt<'_>, mut clip: Bounds<Pixels>,
        composer_top: Option<Pixels>,
    ) -> HistoryTurnSample {
        use HistoryTurnSample::*;
        let empty = Measured { sdk_id: None, user_key: None };
        let Some(top) = composer_top.filter(|y| f32::from(*y).is_finite()) else { return Pending; };
        // Take the real strip above the Composer; a row starting exactly at
        // the upper edge is covered, while a fragment strictly above counts.
        let reference = top.min(clip.bottom());
        clip.size.height = (reference - clip.top()).max(px(0.));
        if clip.size.height <= px(0.) { return Retired; }
        let span = rows.visible_range_between(clip.top(), reference);
        if span.is_empty() { return empty; }
        let witness = span.clone().rev().find(|&i| rows.measurements.exact[i]
            && history_row_relative_y(rows.bounds(i), clip, clip).is_some());
        let end = span.end;
        let Some(witness) = witness else {
            return if rows.measurements.next_gap(span.start..=end - 1).is_some() { Pending } else { empty };
        };
        if rows.measurements.next_gap(witness..=end - 1).is_some() { return Pending; }
        // Any earlier row is above this measured visible witness by row order.
        // This also handles a long reply whose opening user is offscreen at tail.
        let Some((&i, older)) = self.merge_index.users_before(end).split_last() else { return empty; };
        if older.last().is_some_and(|&j| rows.top(j) == rows.top(i)) { return empty; }
        let sdk_id = self.rows[i].sdk_id.as_ref().filter(|id| self.unique_sdk_user(id) == Some(i)).cloned();
        let user_key = self.rows[i].render_key.filter(|&key| self.merge_index.unique_render_user(&self.rows.base, key) == Some(i));
        Measured { sdk_id, user_key }
    }

    fn reading_anchor<'a>(&'a self, rows_at: HistoryRowsAt<'_>, reference: Pixels) -> Option<(&'a str, Pixels)> {
        let end = rows_at.end_at(reference);
        // Include clipped, estimated and unpersisted users. A newer user
        // shadows the old SDK row even if the new one cannot save a receipt.
        let (&i, older) = self.merge_index.users_before(end).split_last()?;
        let y = rows_at.top(i) - reference;
        if older.last().is_some_and(|&j| rows_at.top(j) - reference == y) { return None; }
        let id = self.rows[i].sdk_id.as_deref()?;
        if self.unique_sdk_user(id) != Some(i) || rows_at.measurements.next_gap(i..=end - 1).is_some() { return None; }
        Some((id, y))
    }

    pub(super) fn unique_sdk_user(&self, entry_id: &str) -> Option<usize> {
        self.merge_index.unique_sdk_user(&self.rows.base, entry_id)
    }

    pub(super) fn merge_offset(&self, merge: &MergePlacement, layouts: &HistoryLayouts<'_>, viewport: Bounds<Pixels>,
        clip: Bounds<Pixels>, old: gpui::Point<Pixels>, max: Pixels, window: &mut Window,
    ) -> Option<Pixels> {
        // The first retained visible row with a reachable measured top wins.
        let epsilon = px(0.5 / window.scale_factor());
        let reference = self.reading_reference(viewport);
        let exposed_y = |row: Bounds<Pixels>| history_row_intersects(row, clip).then(|| row.top() - reference);
        merge.rows.iter().find_map(|&(key, relative_y)| {
            let index = self.merge_index.unique(key).filter(|&i| layouts.is_exact(i))?;
            let layout = layouts.bounds(index, window);
            if exposed_y(layout) == Some(relative_y) { return Some(old.y); }
            let y = Self::placement_y(layout, reference, old, max, relative_y, window);
            let actual = window.with_element_offset(gpui::point(px(0.), y - old.y), |window| exposed_y(layouts.bounds(index, window)));
            actual.filter(|&actual| (actual - relative_y).abs() <= epsilon).map(|_| y)
        })
    }

    pub(super) fn preserved_origin(&self, placement: Option<&HistoryPlacement>, layouts: &HistoryLayouts<'_>,
        viewport: Bounds<Pixels>, old: gpui::Point<Pixels>, max: Pixels, window: &mut Window,
    ) -> Option<Pixels> {
        if let Some(HistoryPlacement::Extend { edge, previous_max }) = placement {
            let shift = if *edge == HistoryEdge::Top { max - *previous_max } else { px(0.) };
            return Some((old.y - shift).clamp(-max, px(0.)));
        }
        let HistoryPlacement::Preserve { entry_id, relative_y } = placement? else { return None; };
        let index = self.merge_index.unique_sdk(entry_id)?;
        Some(Self::placement_y(layouts.bounds(index, window), self.reading_reference(viewport),
            old, max, *relative_y, window))
    }

    pub(super) fn placement_y(layout: Bounds<Pixels>, reference: Pixels, old: gpui::Point<Pixels>, max: Pixels,
        relative_y: Pixels, window: &mut Window,
    ) -> Pixels {
        // Strip GPUI's snapped total offset before solving for raw scroll y.
        let total = window.element_offset().y;
        let top = layout.top() - window.pixel_snap(total) + (total - old.y);
        (reference + relative_y - top).clamp(-max, px(0.))
    }

    pub(super) fn resolve_reading_placement(&self, placement: &HistoryPlacement, layouts: &HistoryLayouts<'_>,
        viewport: Bounds<Pixels>, clip: Bounds<Pixels>, old: gpui::Point<Pixels>, max: Pixels,
        window: &mut Window,
    ) -> (Option<Pixels>, HistoryReadingPlacementResult) {
        use HistoryReadingPlacementResult::*;
        let HistoryPlacement::Restore(restore) = placement else {
            let y = self.reading_placement_offset(placement, layouts, viewport, clip, old, max, window);
            return (y, if y.is_some() { Applied } else { Unattainable });
        };
        if !restore.live.get() { return (None, Retired); }
        let Some(anchor) = &restore.anchor else {
            let y = self.reading_placement_offset(&HistoryPlacement::Bottom, layouts, viewport, clip, old, max, window);
            return (y, if y.is_some() { Applied } else { Pending });
        };
        let fail = (None, Unattainable);
        if !anchor.legacy && anchor.relative_y > px(0.) { return fail; }
        let scale = window.scale_factor();
        let epsilon = px(0.5 / scale);
        let reference = if anchor.legacy {
            // Electron used top clearance + min(38% of the unobscured
            // viewport, 260px). The glass transcript supplies its real clip.
            clip.top() + px((0.38 * f32::from(clip.size.height)).min(260.))
        } else {
            self.reading_reference(viewport)
        };
        if reference < clip.top() || reference >= clip.bottom() { return (None, Pending); }
        let rows_at = layouts.at(window);
        if !layouts.measurements.has_height { return (None, Pending); }
        let unique = |id: &str| self.merge_index.unique_sdk(id);
        let user = self.unique_sdk_user(&anchor.user);
        if user.is_none() && unique(&anchor.user).is_some() { return fail; }
        let (i, relative_y) = if let Some(relay) = &anchor.relay {
            let Some(i) = unique(&relay.entry) else { return fail; };
            if !layouts.is_exact(i) { return (None, Pending); }
            if relay.viewport != viewport || relay.clip != clip || relay.scale != scale
                || (relay.height - rows_at.bounds(i).size.height).abs() > epsilon { return fail; }
            if let Some(u) = user {
                if !layouts.exact_span(u.min(i), u.max(i)) { return (None, Pending); }
                if (rows_at.top(u) - rows_at.top(i) + relay.relative_y - anchor.relative_y).abs() > epsilon {
                    return fail;
                }
                (u, anchor.relative_y)
            } else {
                (i, relay.relative_y)
            }
        } else {
            let Some(i) = user else { return fail; };
            (i, anchor.relative_y)
        };
        if !layouts.is_exact(i) || rows_at.bounds(i).size.height <= px(0.) { return (None, Pending); }
        let target = rows_at.top(i) - relative_y;
        let end = rows_at.end_at(target).max(i + 1);
        if !layouts.exact_span(i, end - 1) { return (None, Pending); }
        let total = window.element_offset().y;
        let top = rows_at.top(i) - window.pixel_snap(total) + (total - old.y);
        let desired = reference + relative_y - top;
        if !f32::from(desired).is_finite() { return fail; }
        // Test the turn at the intended reference, even when it extends beyond
        // this window. A later user (including an unpersisted user) ends it.
        if self.merge_index.next_turn_break(user.map_or(0, |u| u + 1))
            .is_some_and(|j| rows_at.top(j) <= target) { return fail; }
        if desired < -max - epsilon || desired > epsilon {
            let edge = if desired < -max { HistoryEdge::Bottom } else { HistoryEdge::Top };
            // Reverse extension keeps the original user in the overlap;
            // forward extension may hand off any contiguous measured row.
            let range = match edge {
                HistoryEdge::Top => i..i + usize::from(user == Some(i)),
                HistoryEdge::Bottom => i..layouts.measurements.next_gap(i..=self.rows.len() - 1).unwrap_or(self.rows.len()),
            };
            let candidates = range.filter_map(|j| {
                let entry = self.rows[j].sdk_id.as_ref()?;
                let height = rows_at.bounds(j).size.height;
                if unique(entry) != Some(j) || height <= px(0.) { return None; }
                Some(ReadingRelay { entry: entry.clone(), relative_y: rows_at.top(j) - target,
                    height, viewport, clip, scale })
            }).collect();
            return (None, Extend(edge, candidates));
        }
        let y = desired.clamp(-max, px(0.));
        let valid = window.with_element_offset(gpui::point(px(0.), y - old.y), |window| {
            let actual = layouts.bounds(i, window).top() - reference;
            (actual - relative_y).abs() <= epsilon
                && layouts.at(window).visible_exact(reference, clip).next().is_some()
        });
        if valid { (Some(y), Applied) } else { fail }
    }

    fn reading_placement_offset(&self, placement: &HistoryPlacement, layouts: &HistoryLayouts<'_>,
        viewport: Bounds<Pixels>, clip: Bounds<Pixels>, old: gpui::Point<Pixels>, max: Pixels,
        window: &mut Window,
    ) -> Option<Pixels> {
        let epsilon = px(0.5 / window.scale_factor());
        let (y, expected) = match placement {
            HistoryPlacement::Bottom => (-max, None),
            HistoryPlacement::Preserve { entry_id, relative_y } => {
                if !f32::from(*relative_y).is_finite() || *relative_y > px(0.) { return None; }
                let index = self.unique_sdk_user(entry_id)?;
                if !layouts.is_exact(index) { return None; }
                let layout = layouts.bounds(index, window);
                let y = Self::placement_y(layout, self.reading_reference(viewport), old, max, *relative_y, window);
                (y, Some((entry_id, *relative_y)))
            }
            HistoryPlacement::Top | HistoryPlacement::FollowBottom | HistoryPlacement::Extend { .. }
                | HistoryPlacement::Keyword { .. } | HistoryPlacement::Jump { .. } | HistoryPlacement::Restore(_) => return None,
        };
        // Trial the in-range candidate under GPUI's actual snapping before
        // changing the handle or prepainting any rows. A clamp alone proves nothing.
        let MeasuredRows { anchor, any_visible, .. } = window.with_element_offset(gpui::point(px(0.), y - old.y), |window| {
            self.measure_rows(layouts.at(window), viewport, clip, false)
        });
        if !any_visible { return None; }
        if let Some((entry_id, requested)) = expected {
            let (actual_id, actual_y) = anchor?;
            if &actual_id != entry_id || (actual_y - requested).abs() > epsilon { return None; }
        }
        Some(y)
    }
}
