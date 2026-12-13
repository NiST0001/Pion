//! Physical-pixel layout and local byte charge for the transcript replay atlas.

/// One 8 B/px linear crop and two 4 B/px display snapshots.
const BYTES_PER_PIXEL: u64 = 16;
/// Computes the byte extent of a nonempty atlas, including unused columns.
pub fn local_bytes([width, height]: [u32; 2]) -> Option<u64> {
    if width == 0 || height == 0 { return None; }
    (u64::from(width) * u64::from(height)).checked_mul(BYTES_PER_PIXEL)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReplayAtlas {
    pub size: [u32; 2],
    pub lower_y: Option<u32>,
    pub topbar_y: Option<u32>,
    pub foreground_y: Option<u32>,
    pub bytes: u64,
}

impl ReplayAtlas {
    /// Round only the allocation tail. The current crops, including each
    /// source's row offset, stay tightly packed as the drawer slides.
    pub fn drawer_capacity(mut self, viewport_height: u32) -> Self {
        if self.lower_y.is_some() && self.size[1] < viewport_height {
            let rows = self.size[1].checked_next_multiple_of(256).unwrap_or(viewport_height);
            let size = [self.size[0], rows.min(viewport_height)];
            if let Some(bytes) = local_bytes(size) {
                self.size = size;
                self.bytes = bytes;
            }
        }
        self
    }

    /// Packs Lower first, then Topbar, both left-aligned. An absent band takes
    /// no rows; a present band must have positive width and height. An empty,
    /// overflowing atlas has no layout.
    pub fn new(lower: Option<[u32; 2]>, topbar: Option<[u32; 2]>) -> Option<Self> {
        Self::new_with_foreground(lower, topbar, None)
    }

    /// Packs independent Composer, Topbar and Popup sources in that order.
    pub fn new_with_foreground(lower: Option<[u32; 2]>, topbar: Option<[u32; 2]>, foreground: Option<[u32; 2]>) -> Option<Self> {
        if [lower, topbar, foreground].into_iter().flatten().any(|size| size.contains(&0)) {
            return None;
        }
        let [lower_w, lower_h] = lower.unwrap_or([0, 0]);
        let [topbar_w, topbar_h] = topbar.unwrap_or([0, 0]);
        let [foreground_w, foreground_h] = foreground.unwrap_or([0, 0]);
        let foreground_y = lower_h.checked_add(topbar_h)?;
        let size = [lower_w.max(topbar_w).max(foreground_w), foreground_y.checked_add(foreground_h)?];
        Some(Self {
            size,
            lower_y: lower.map(|_| 0),
            topbar_y: topbar.map(|_| lower_h),
            foreground_y: foreground.map(|_| foreground_y),
            bytes: local_bytes(size)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawer_reuses_storage_but_moves_the_following_sources() {
        let atlas = |h| ReplayAtlas::new_with_foreground(Some([800, h]), Some([1200, 91]), Some([400, 100]))
            .unwrap().drawer_capacity(720);
        for h in [140, 210, 300, 285, 150] {
            let a = atlas(h);
            assert_eq!(a.size, [1200, 512]);
            assert_eq!(a.bytes, 1200 * 512 * 16);
            assert_eq!((a.topbar_y, a.foreground_y), (Some(h), Some(h + 91)));
        }
        assert_eq!(atlas(400).size[1], 720);
        assert_eq!(atlas(600).size[1], 791);
        assert_eq!(ReplayAtlas::new(None, Some([1200, 91])).unwrap().drawer_capacity(720).size[1], 91);
    }

    #[test]
    fn layouts_keep_lower_then_topbar_and_charge_padding() {
        let lower = Some([20, 5]);
        let topbar = Some([30, 8]);
        let dual = ReplayAtlas::new(lower, topbar).unwrap();
        assert_eq!(dual.size, [30, 13]);
        assert_eq!((dual.lower_y, dual.topbar_y), (Some(0), Some(5)));
        assert_eq!(dual.bytes, 30 * 13 * 16);

        let lower_only = ReplayAtlas::new(lower, None).unwrap();
        assert_eq!(
            (lower_only.size, lower_only.lower_y, lower_only.topbar_y),
            ([20, 5], Some(0), None)
        );
        let topbar_only = ReplayAtlas::new(None, topbar).unwrap();
        assert_eq!(
            (topbar_only.size, topbar_only.lower_y, topbar_only.topbar_y),
            ([30, 8], None, Some(0))
        );
    }

    #[test]
    fn three_sources_pack_independently_and_charge_all_rows() {
        let atlas = ReplayAtlas::new_with_foreground(Some([20, 5]), Some([30, 8]), Some([40, 3])).unwrap();
        assert_eq!(atlas.size, [40, 16]);
        assert_eq!((atlas.lower_y, atlas.topbar_y, atlas.foreground_y), (Some(0), Some(5), Some(13)));
        assert_eq!(atlas.bytes, 40 * 16 * 16);
        let popup = ReplayAtlas::new_with_foreground(None, None, Some([10, 2])).unwrap();
        assert_eq!(popup.foreground_y, Some(0));
        assert_eq!(ReplayAtlas::new_with_foreground(Some([1024, 1022]), Some([1, 1]), Some([1, 2])).unwrap().bytes,
            1024 * 1025 * 16);
        assert!(ReplayAtlas::new_with_foreground(Some([1, u32::MAX]), None, Some([1, 1])).is_none());
    }

    #[test]
    fn atlas_extent_has_no_policy_byte_ceiling() {
        assert_eq!(local_bytes([1024, 1024]), Some(16_777_216));
        assert_eq!(local_bytes([1_048_577, 1]), Some(16_777_232));
        let lower = Some([1024, 1023]);
        assert_eq!(ReplayAtlas::new(lower, Some([1, 2])).unwrap().bytes, 16_793_600);
        assert!(ReplayAtlas::new(lower, None).is_some());
    }

    #[test]
    fn empty_degenerate_and_overflowing_extents_are_rejected() {
        assert!(ReplayAtlas::new(None, None).is_none());
        assert!(ReplayAtlas::new(Some([0, 2]), Some([1, 1])).is_none());
        assert!(ReplayAtlas::new(Some([1, 1]), Some([2, 0])).is_none());
        assert!(ReplayAtlas::new(Some([1, u32::MAX]), Some([1, 1])).is_none());
        assert_eq!(local_bytes([0, 1]), None);
        assert_eq!(local_bytes([u32::MAX, u32::MAX]), None);
    }
}
